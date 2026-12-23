//! rusEFI's trigger loggers (the definition's `[LoggerDefinition]`) and the log
//! of every channel its `[Datalog]` section lists.
//!
//! A logger record is a big-endian number; `recordField` rows give the first
//! bit and the width of each value in it.

use crate::lang::{tr, trf};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};

#[derive(Clone, Debug, PartialEq)]
pub struct RecordField {
    pub name: String,
    pub label: String,
    pub start: u32,
    pub bits: u32,
    pub scale: f64,
}

/// One `loggerDef`.
#[derive(Clone, Debug, Default)]
pub struct LoggerDef {
    pub title: String,
    pub start: Vec<u8>,
    pub stop: Vec<u8>,
    pub read: Vec<u8>,
    pub record: usize,
    pub fields: Vec<RecordField>,
}

impl LoggerDef {
    pub fn usable(&self) -> bool {
        // Only logger switching messages are ever sent.
        [&self.start, &self.stop, &self.read].iter().all(|m| m.first() == Some(&b'l'))
            && (1..=8).contains(&self.record)
            && self.fields.iter().any(|f| f.name == "refTime")
    }
}

/// Take one row of `[LoggerDefinition]`.
pub fn logger_line(out: &mut Vec<LoggerDef>, key: &str, parts: &[String]) {
    let text = |i: usize| parts.get(i).cloned().unwrap_or_default();
    if key == "loggerDef" {
        out.push(LoggerDef { title: text(1), ..LoggerDef::default() });
        return;
    }
    let Some(l) = out.last_mut() else { return };
    let message = || crate::ecudef::message(&text(0)).unwrap_or_default();
    match key {
        "startCommand" => l.start = message(),
        "stopCommand" => l.stop = message(),
        "dataReadCommand" => l.read = message(),
        "recordDef" => l.record = text(2).parse().unwrap_or(0),
        "recordField" => {
            if let (Ok(start), Ok(bits)) = (text(2).parse::<u32>(), text(3).parse::<u32>()) {
                if bits >= 1 && start + bits <= 64 {
                    let scale = text(4).parse().unwrap_or(1.0);
                    l.fields.push(RecordField { name: text(0), label: text(1), start, bits, scale });
                }
            }
        }
        _ => {}
    }
}

/// Most events kept; the oldest go first.
const MAX_EVENTS: usize = 200_000;

/// What a trigger logger has sent so far.
#[derive(Default)]
pub struct Capture {
    pub def: LoggerDef,
    /// Time in ms since the first event, and the record.
    pub events: Vec<(f64, u64)>,
    /// Time the current run of buffers has reached, and the last raw stamp.
    clock: f64,
    last: Option<f64>,
    /// Milliseconds across the graph.
    pub window: f32,
}

fn value(f: &RecordField, record: u64) -> u64 {
    (record >> f.start) & (u64::MAX >> (64 - f.bits))
}

impl Capture {
    pub fn new(def: LoggerDef) -> Capture {
        Capture { def, window: 100.0, ..Capture::default() }
    }

    /// Add one buffer of records.
    pub fn add(&mut self, data: &[u8]) {
        let Some(stamp) = self.def.fields.iter().find(|f| f.name == "refTime").cloned() else { return };
        for chunk in data.chunks_exact(self.def.record) {
            let record = chunk.iter().fold(0u64, |v, &b| (v << 8) | u64::from(b));
            let t = value(&stamp, record) as f64 * stamp.scale;
            // Stamps count from the start of each buffer, so they step back
            // between buffers; the gap there is not known and counts as none.
            if let Some(last) = self.last {
                self.clock += (t - last).max(0.0);
            }
            self.last = Some(t);
            self.events.push((self.clock, record));
        }
        if self.events.len() > MAX_EVENTS {
            self.events.drain(..self.events.len() - MAX_EVENTS);
        }
    }

    /// Fields shown as lanes: the flags that were ever on.
    fn lanes(&self) -> Vec<&RecordField> {
        let seen = self.events.iter().fold(0u64, |v, e| v | e.1);
        self.def
            .fields
            .iter()
            .filter(|f| f.bits == 1 && (value(f, seen) != 0 || matches!(f.name.as_str(), "priLevel" | "secLevel")))
            .collect()
    }

    pub fn to_csv(&self) -> String {
        let flags: Vec<&RecordField> = self.def.fields.iter().filter(|f| f.bits == 1).collect();
        let mut out = String::from("Time (ms);Since previous (ms)");
        for f in &flags {
            out.push(';');
            out.push_str(&f.label);
        }
        out.push('\n');
        let mut before = None;
        for &(t, r) in &self.events {
            out.push_str(&format!("{t:.3};{:.3}", t - before.unwrap_or(t)));
            before = Some(t);
            for f in &flags {
                out.push_str(&format!(";{}", value(f, r)));
            }
            out.push('\n');
        }
        out
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(trf("{}: {} events", &[&tr(&self.def.title), &self.events.len()]));
            ui.label(tr("Time across:"));
            ui.add(egui::Slider::new(&mut self.window, 10.0..=5000.0).logarithmic(true).suffix(" ms"));
        });
        let (resp, p) = ui.allocate_painter(ui.available_size(), Sense::hover());
        let rect = resp.rect;
        p.rect_filled(rect, 6.0, Color32::from_rgb(14, 16, 21));
        if self.events.len() < 2 {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                tr("Waiting for trigger events. Turn the engine or start the trigger simulator."),
                FontId::proportional(16.0),
                Color32::from_gray(160),
            );
            return;
        }
        let lanes = self.lanes();
        if lanes.is_empty() {
            return;
        }
        let right = self.events[self.events.len() - 1].0;
        let left = right - f64::from(self.window);
        let start = self.events.partition_point(|e| e.0 < left).saturating_sub(1);
        let visible = &self.events[start..];
        let plot = Rect::from_min_max(rect.min + vec2(90.0, 6.0), rect.max - vec2(8.0, 6.0));
        let x_of = |t: f64| plot.left() + ((t - left) / f64::from(self.window)).clamp(0.0, 1.0) as f32 * plot.width();
        let height = plot.height() / lanes.len() as f32;
        for (i, f) in lanes.iter().enumerate() {
            let top = plot.top() + i as f32 * height;
            let (high, low) = (top + height * 0.2, top + height * 0.85);
            p.text(pos2(rect.left() + 6.0, (high + low) / 2.0), Align2::LEFT_CENTER, &f.label, FontId::proportional(12.0), Color32::from_gray(190));
            let y = |r: u64| if value(f, r) != 0 { high } else { low };
            let mut points = vec![pos2(x_of(visible[0].0), y(visible[0].1))];
            for pair in visible.windows(2) {
                let x = x_of(pair[1].0);
                points.push(pos2(x, y(pair[0].1)));
                points.push(pos2(x, y(pair[1].1)));
            }
            p.add(egui::Shape::line(points, Stroke::new(1.3, Color32::from_rgb(90, 190, 255))));
        }
    }
}

/// Every channel of the definition's datalog, one row per live block.
#[derive(Default)]
pub struct FullLog {
    pub source: String,
    pub captured: String,
    pub names: Vec<String>,
    pub units: Vec<String>,
    pub rows: Vec<(f32, Vec<f32>)>,
    /// Row before which each mark goes.
    pub marks: Vec<usize>,
}

/// About two hours at the pace a whole block arrives.
pub const FULL_ROWS: usize = 40_000;

impl FullLog {
    pub fn to_msl(&self) -> String {
        let mut out = format!("\"{}\"\n\"Capture Date: {}\"\nTime", self.source, self.captured);
        for n in &self.names {
            out.push('\t');
            out.push_str(n);
        }
        out.push_str("\ns");
        for u in &self.units {
            out.push('\t');
            out.push_str(u);
        }
        out.push('\n');
        let mut marks = self.marks.iter().enumerate().peekable();
        for (i, (t, values)) in self.rows.iter().enumerate() {
            while let Some((n, _)) = marks.next_if(|m| *m.1 <= i) {
                out.push_str(&mark(n, &self.captured));
            }
            out.push_str(&format!("{t:.3}"));
            for v in values {
                out.push('\t');
                out.push_str(&crate::msq::number(f64::from(*v)));
            }
            out.push('\n');
        }
        for (n, _) in marks {
            out.push_str(&mark(n, &self.captured));
        }
        out
    }
}

/// A mark line as the original writes it.
pub fn mark(n: usize, date: &str) -> String {
    format!("MARK {:03} - - {date}\n", n + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> LoggerDef {
        let mut out = vec![];
        for line in [
            ("loggerDef", vec!["compositeLogger", "Composite Logger", "composite"]),
            ("startCommand", vec!["l\\x01"]),
            ("stopCommand", vec!["l\\x02"]),
            ("dataReadCommand", vec!["l\\x03"]),
            ("recordDef", vec!["0", "0", "8"]),
            ("recordField", vec!["refTime", "RefTime", "0", "32", "0.001", "ms"]),
            ("recordField", vec!["priLevel", "PriLevel", "32", "1", "1", "Flag"]),
            ("recordField", vec!["coil1", "Coil 1", "40", "1", "1", "Flag"]),
        ] {
            let parts: Vec<String> = line.1.iter().map(|s| s.to_string()).collect();
            logger_line(&mut out, line.0, &parts);
        }
        out.remove(0)
    }

    #[test]
    fn records_are_read_from_the_high_end() {
        let d = def();
        assert!(d.usable());
        let mut c = Capture::new(d);
        // As the firmware sends it: the packed record with its bytes reversed.
        let record = |us: u32, flags: u8, coil: u8| {
            let mut b = [0, 0, coil, flags, 0, 0, 0, 0];
            b[4..].copy_from_slice(&us.to_be_bytes());
            b
        };
        c.add(&[record(1000, 1, 0), record(3500, 0, 1)].concat());
        c.add(&record(200, 1, 0));
        let times: Vec<f64> = c.events.iter().map(|e| e.0).collect();
        assert_eq!(times, [0.0, 2.5, 2.5]);
        assert_eq!(c.to_csv().lines().nth(2), Some("2.500;2.500;0;1"));
    }

    #[test]
    fn marks_go_between_rows() {
        let log = FullLog {
            source: "s".into(),
            captured: "d".into(),
            names: vec!["A".into()],
            units: vec!["u".into()],
            rows: vec![(0.0, vec![1.0]), (1.0, vec![2.0])],
            marks: vec![1, 2],
        };
        let text = log.to_msl();
        let lines: Vec<&str> = text.lines().skip(4).collect();
        assert_eq!(lines, ["0.000\t1.0", "MARK 001 - - d", "1.000\t2.0", "MARK 002 - - d"]);
    }
}
