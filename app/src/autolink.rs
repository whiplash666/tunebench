//! Going online by itself once a project is open, as the original does
//! (MECHANICS.md, "Opening the last project and going online").

use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the list of ports is looked at while waiting.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// How long to leave a port that may simply be tried again.
const RETRY_AFTER: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct AutoLink {
    armed: bool,
    /// The port that let us down; left alone until it has been unplugged, so
    /// that a board is not restarted over and over by reopening it.
    failed: Option<String>,
    looked: Option<Instant>,
}

impl AutoLink {
    pub fn start(&mut self) {
        *self = AutoLink { armed: true, ..AutoLink::default() };
    }

    pub fn stop(&mut self) {
        self.armed = false;
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    /// A port that would not open was not touched, and opening a Bluetooth
    /// one restarts nothing: those are tried again shortly.
    pub fn failed(&mut self, port: &str, opened: bool) {
        if !opened || port.contains("rfcomm") {
            self.looked = Some(Instant::now() + RETRY_AFTER - LOOK_EVERY);
        } else {
            self.failed = Some(port.to_string());
            self.looked = Some(Instant::now());
        }
    }

    /// Is it time to look at the ports again?
    pub fn due(&mut self) -> bool {
        let due = self.armed && self.looked.is_none_or(|t| t.elapsed() >= LOOK_EVERY);
        if due {
            self.looked = Some(Instant::now());
        }
        due
    }

    /// The port to connect to now, if any. `all` are the ports present and
    /// `usb` those of them that are USB devices.
    pub fn choose(&mut self, all: &[String], usb: &[String], known: [Option<&str>; 2]) -> Option<String> {
        if !self.armed {
            return None;
        }
        if self.failed.as_ref().is_some_and(|f| !all.contains(f)) {
            self.failed = None;
        }
        let known = known.into_iter().flatten().find_map(|k| all.iter().find(|p| *p == k));
        let only = match usb {
            [one] => Some(one),
            _ => None,
        };
        known.or(only).filter(|p| self.failed.as_ref() != Some(*p)).cloned()
    }
}

fn memory() -> Option<PathBuf> {
    Some(crate::project::settings_folder()?.join("last-port"))
}

/// The port a real engine computer last answered on.
pub fn last_port() -> Option<String> {
    let text = std::fs::read_to_string(memory()?).ok()?;
    Some(text.trim().to_string()).filter(|p| !p.is_empty())
}

pub fn remember_port(port: &str) {
    let Some(file) = memory() else { return };
    // Losing this only means the port is looked for again.
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, port);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_a_known_port_or_the_only_usb_one() {
        let mut auto = AutoLink::default();
        let two = names(&["/dev/ttyACM0", "/dev/ttyUSB0", "/dev/ttyS0"]);
        let usb = &two[..2];
        assert_eq!(auto.choose(&two, usb, [None, None]), None, "not started");
        auto.start();
        assert_eq!(auto.choose(&two, usb, [None, None]), None, "two to guess between");
        assert_eq!(auto.choose(&two, usb, [Some("/dev/ttyUSB0"), None]).as_deref(), Some("/dev/ttyUSB0"));
        assert_eq!(auto.choose(&two, usb, [Some("COM3"), Some("/dev/ttyACM0")]).as_deref(), Some("/dev/ttyACM0"));
        let one = names(&["/dev/ttyACM1", "/dev/ttyS0"]);
        assert_eq!(auto.choose(&one, &one[..1], [Some("/dev/ttyACM0"), Some("COM10")]).as_deref(), Some("/dev/ttyACM1"));
        assert_eq!(auto.choose(&one[1..], &[], [None, None]), None, "never a built-in socket");
    }

    #[test]
    fn bluetooth_and_busy_ports_are_tried_again() {
        let mut auto = AutoLink::default();
        auto.start();
        for (port, opened) in [("/dev/rfcomm0", true), ("/dev/ttyACM0", false)] {
            let there = names(&[port]);
            auto.failed(port, opened);
            assert!(!auto.due(), "not at once");
            assert_eq!(auto.choose(&there, &[], [Some(port), None]).as_deref(), Some(port));
        }
    }

    #[test]
    fn a_port_that_failed_waits_to_be_plugged_in_again() {
        let mut auto = AutoLink::default();
        auto.start();
        let there = names(&["/dev/ttyACM0"]);
        auto.failed("/dev/ttyACM0", true);
        assert_eq!(auto.choose(&there, &there, [None, None]), None);
        assert_eq!(auto.choose(&[], &[], [None, None]), None);
        assert_eq!(auto.choose(&there, &there, [None, None]).as_deref(), Some("/dev/ttyACM0"));
        auto.stop();
        assert_eq!(auto.choose(&there, &there, [None, None]), None);
    }
}
