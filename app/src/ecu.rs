//! Live readings from a real engine computer over USB or serial.
//!
//! A Speeduino is only read: "who are you" (`Q`) and "send your live values"
//! (`r`). A rusEFI is read the same way (`S`, `O`) until the person asks to
//! burn the open tune: then its pages are read (`R`), the differences written
//! (`C`), read back, and burned (`B`). A test or stimulator button sends the
//! definition's own `Z` command. The trigger logger is switched and read with `l`.
//! Nothing else is ever sent.

use crate::flash::{Page, Plan};
use crate::lang::{tr, trf};
use crate::channels::{Ch, Sample};
use crate::rusefi::{self, Definition};
use crate::sim::Flags;
use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BAUD: u32 = 115_200;
/// How many bytes of live values are asked for, from the first.
const LIVE_LEN: usize = 26;

/// One set of live values as the engine computer sent them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub engine_bits: u8,
    pub map: f32,
    pub iat: f32,
    pub clt: f32,
    pub batt: f32,
    pub afr: f32,
    pub ego: f32,
    pub warmup: f32,
    pub rpm: f32,
    pub accel: f32,
    pub ve: f32,
    pub afr_target: f32,
    pub pw_ms: f32,
    pub advance: f32,
    pub tps: f32,
}

impl Reading {
    /// Decode the start of Speeduino's live-value block.
    pub fn parse(d: &[u8]) -> Option<Reading> {
        if d.len() < LIVE_LEN {
            return None;
        }
        let word = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]) as f32;
        let r = Reading {
            engine_bits: d[2],
            map: word(4),
            iat: d[6] as f32 - 40.0,
            clt: d[7] as f32 - 40.0,
            batt: d[9] as f32 / 10.0,
            afr: d[10] as f32 / 10.0,
            ego: d[11] as f32,
            warmup: d[13] as f32,
            rpm: word(14),
            accel: d[16] as f32 * 2.0,
            ve: d[19] as f32,
            afr_target: d[20] as f32 / 10.0,
            pw_ms: word(21) / 1000.0,
            advance: d[24] as i8 as f32,
            tps: d[25] as f32 / 2.0,
        };
        // Reject obvious line noise.
        (r.rpm <= 20_000.0 && r.map <= 600.0 && r.batt <= 30.0 && r.tps <= 100.0).then_some(r)
    }

    pub fn sample(&self, squirts: u32) -> Sample {
        let mut s = Sample::default();
        let period_ms = 120_000. / self.rpm.max(100.);
        let duty = if self.rpm > 0.0 { (self.pw_ms * squirts as f32 / period_ms * 100.).min(100.) } else { 0.0 };
        for (c, v) in [
            (Ch::Rpm, self.rpm),
            (Ch::Map, self.map),
            (Ch::Tps, self.tps),
            (Ch::Afr, self.afr),
            (Ch::AfrTarget, self.afr_target),
            (Ch::Clt, self.clt),
            (Ch::Iat, self.iat),
            (Ch::Advance, self.advance),
            (Ch::Pw, self.pw_ms),
            (Ch::Duty, duty),
            (Ch::Batt, self.batt),
            (Ch::Ve, self.ve),
            (Ch::Ego, self.ego),
            (Ch::Warmup, self.warmup),
            (Ch::Accel, self.accel),
            // Not among the values it sends.
            (Ch::Dwell, f32::NAN),
        ] {
            s.set(c, v);
        }
        s
    }

    pub fn flags(&self) -> Flags {
        let bit = |n: u8| self.engine_bits & (1 << n) != 0;
        Flags {
            running: bit(0),
            cranking: bit(1),
            warmup: bit(3),
            accel: bit(4),
            closed_loop: bit(0) && (self.ego - 100.0).abs() > 0.5,
            ..Flags::default()
        }
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Newer firmware wraps each message in a length and a checksum.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Framing {
    Checked,
    Plain,
}

/// Read until `want` bytes arrived, the line went quiet or `patience` ran out.
fn read_some(port: &mut impl Read, want: usize, patience: Duration) -> std::io::Result<Vec<u8>> {
    let started = Instant::now();
    let mut got = Vec::new();
    let mut buf = [0u8; 256];
    while got.len() < want {
        let room = buf.len().min(want - got.len());
        match port.read(&mut buf[..room]) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                if !got.is_empty() || started.elapsed() >= patience {
                    break;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
        if started.elapsed() >= patience {
            break;
        }
    }
    Ok(got)
}

/// Send a request and return the answer's contents, if it is intact.
fn ask(port: &mut (impl Read + Write), framing: Framing, request: &[u8], reply_len: usize) -> std::io::Result<Option<Vec<u8>>> {
    ask_within(port, framing, request, reply_len, Duration::from_millis(400))
}

fn ask_within(
    port: &mut (impl Read + Write),
    framing: Framing,
    request: &[u8],
    reply_len: usize,
    patience: Duration,
) -> std::io::Result<Option<Vec<u8>>> {
    match framing {
        Framing::Plain => {
            port.write_all(request)?;
            port.flush()?;
            let got = read_some(port, reply_len, patience)?;
            Ok((!got.is_empty()).then_some(got))
        }
        Framing::Checked => {
            let mut frame = (request.len() as u16).to_be_bytes().to_vec();
            frame.extend_from_slice(request);
            frame.extend_from_slice(&crc32(request).to_be_bytes());
            port.write_all(&frame)?;
            port.flush()?;
            let head = read_exactly(port, 2, patience)?;
            let Some(head) = head else { return Ok(None) };
            let len = u16::from_be_bytes([head[0], head[1]]) as usize;
            if len == 0 || len > 2048 {
                return Ok(None);
            }
            let Some(rest) = read_exactly(port, len + 4, patience)? else { return Ok(None) };
            let (body, sum) = rest.split_at(len);
            // The first byte of the body is a status. The high bit marks an error.
            let intact = crc32(body).to_be_bytes() == sum && body[0] & 0x80 == 0;
            Ok(intact.then(|| body[1..].to_vec()))
        }
    }
}

fn read_exactly(port: &mut impl Read, n: usize, patience: Duration) -> std::io::Result<Option<Vec<u8>>> {
    let started = Instant::now();
    let mut got = Vec::with_capacity(n);
    while got.len() < n && started.elapsed() < patience {
        let more = read_some(port, n - got.len(), patience.saturating_sub(started.elapsed()))?;
        got.extend(more);
    }
    Ok((got.len() == n).then_some(got))
}

/// Releases from August 2021 (“202108”) on accept wrapped messages.
fn understands_checked(signature: &str) -> bool {
    signature
        .split(|c: char| !c.is_ascii_digit())
        .find(|n| n.len() == 6)
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|version| version >= 202_108)
}

/// Ask the computer what it is. Also says whether it needed a wrapped message.
fn identify(port: &mut (impl Read + Write)) -> std::io::Result<Option<(String, bool)>> {
    for framing in [Framing::Plain, Framing::Checked] {
        if let Some(bytes) = ask(port, framing, b"Q", 64)? {
            let text: String = bytes.iter().filter(|b| b.is_ascii_graphic() || **b == b' ').map(|&b| b as char).collect();
            if text.trim().len() >= 3 {
                return Ok(Some((text.trim().to_string(), framing == Framing::Checked)));
            }
        }
        // Let the computer give up on anything it only half understood.
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(None)
}

fn live_values(port: &mut (impl Read + Write), framing: Framing) -> std::io::Result<Option<Reading>> {
    let len = (LIVE_LEN as u16).to_le_bytes();
    let request = [b'r', 0, 0x30, 0, 0, len[0], len[1]];
    let reply = ask(port, framing, &request, LIVE_LEN + 2)?;
    Ok(reply.and_then(|r| match framing {
        Framing::Checked => Reading::parse(&r),
        // The plain reply repeats the command before the values.
        Framing::Plain => r.strip_prefix(&[b'r', 0x30]).and_then(Reading::parse),
    }))
}

/// Which kind of engine computer to talk to.
#[derive(Clone)]
pub enum Board {
    Speeduino,
    /// Needs the definition file of its firmware.
    Rusefi(Arc<Definition>),
}

pub enum Event {
    Connected(String),
    Data(Box<(Sample, Flags)>),
    Failed(String),
    /// The port would not open, so nothing reached the engine computer.
    Unopened(String),
    /// The pages asked for.
    Pages(Result<Vec<Vec<u8>>, String>),
    /// A burn finished, or why it did not.
    Burned(Result<(), String>),
    /// A test command was taken, or why it was not sent.
    Commanded(Result<(), String>),
    /// One buffer from the trigger logger.
    Teeth(Vec<u8>),
    /// Every logged channel of one live block.
    Full(Vec<f32>),
}

/// Something beyond reading live values. Only a rusEFI takes these.
pub enum Job {
    ReadPages(Vec<Page>),
    Burn(Box<Plan>),
    /// A test or stimulator message. `still`: only with the engine stopped.
    Command { bytes: Vec<u8>, still: bool },
    /// Start the definition's trigger logger of this number, or stop it.
    Logger(Option<usize>),
    /// Read the whole block and report every logged channel.
    FullLog(bool),
}

/// Largest piece of a page moved in one message.
const PIECE: usize = 512;

fn page_request(command: u8, page: &Page, at: usize, count: usize) -> Vec<u8> {
    let mut r = vec![command, page.id[0], page.id[1]];
    r.extend((at as u16).to_le_bytes());
    r.extend((count as u16).to_le_bytes());
    r
}

fn read_page(port: &mut (impl Read + Write), def: &Definition, page: &Page) -> std::io::Result<Option<Vec<u8>>> {
    let piece = def.chunk.min(PIECE);
    let mut got = Vec::with_capacity(page.size);
    while got.len() < page.size {
        let count = piece.min(page.size - got.len());
        match ask_within(port, Framing::Checked, &page_request(b'R', page, got.len(), count), count, def.patience)? {
            Some(part) if part.len() == count => got.extend(part),
            _ => return Ok(None),
        }
    }
    Ok(Some(got))
}

fn read_pages(port: &mut (impl Read + Write), def: &Definition, pages: &[Page]) -> std::io::Result<Option<Vec<Vec<u8>>>> {
    let mut out = vec![];
    for page in pages {
        match read_page(port, def, page)? {
            Some(bytes) => out.push(bytes),
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}

/// Send every stretch of `new` that differs from `old`.
fn write_differences(
    port: &mut (impl Read + Write),
    def: &Definition,
    page: &Page,
    old: &[u8],
    new: &[u8],
) -> std::io::Result<bool> {
    let piece = def.chunk.min(PIECE);
    let mut at = 0;
    while at < new.len() {
        if old[at] == new[at] {
            at += 1;
            continue;
        }
        let end = (at + piece).min(new.len());
        // Stop after the last differing byte of this piece.
        let end = (at..end).rev().find(|&i| old[i] != new[i]).map_or(end, |i| i + 1);
        let mut request = page_request(b'C', page, at, end - at);
        request.extend(&new[at..end]);
        if ask_within(port, Framing::Checked, &request, 0, def.patience)?.is_none() {
            return Ok(false);
        }
        at = end;
    }
    Ok(true)
}

fn command(port: &mut (impl Read + Write), def: &Definition, bytes: &[u8], still: bool) -> std::io::Result<Result<(), String>> {
    if still {
        let rpm = rusefi_block(port, def, def.needed())?.and_then(|b| def.decode(&b)).map(|(s, _)| s.get(Ch::Rpm));
        match rpm {
            Some(rpm) if rpm == 0.0 => {}
            Some(_) => return Ok(Err(tr("The engine is turning, so the test was not started.").into())),
            None => return Ok(Err(tr("The engine computer did not answer. The test was not started.").into())),
        }
    }
    Ok(match ask_within(port, Framing::Checked, bytes, 0, def.patience)? {
        Some(_) => Ok(()),
        None => Err(tr("The engine computer did not confirm the command.").into()),
    })
}

fn burn(port: &mut (impl Read + Write), discard_input: &impl Fn(), def: &Definition, plan: &Plan) -> std::io::Result<Result<(), String>> {
    let silent = || tr("The engine computer did not answer. Nothing was burned.").to_string();
    // Writing to a turning engine changes fuel and spark under it.
    let rpm = rusefi_block(port, def, def.needed())?.and_then(|b| def.decode(&b)).map(|(s, _)| s.get(Ch::Rpm));
    match rpm {
        Some(rpm) if rpm == 0.0 => {}
        Some(_) => return Ok(Err(tr("The engine is turning. Stop it before burning.").into())),
        None => return Ok(Err(silent())),
    }
    match read_pages(port, def, &plan.pages)? {
        Some(now) if now == plan.before => {}
        Some(_) => return Ok(Err(tr("The engine computer's settings changed meanwhile. Nothing was written.").into())),
        None => return Ok(Err(silent())),
    }
    let mut written = true;
    for (i, page) in plan.pages.iter().enumerate() {
        written = written && write_differences(port, def, page, &plan.before[i], &plan.after[i])?;
    }
    if written && read_pages(port, def, &plan.pages)?.as_ref() == Some(&plan.after) {
        for (i, page) in plan.pages.iter().enumerate() {
            if plan.before[i] == plan.after[i] {
                continue;
            }
            let request = [b'B', page.id[0], page.id[1]];
            if ask_within(port, Framing::Checked, &request, 0, def.patience)?.is_none() {
                return Ok(Err(tr("The burn was not confirmed. Read the settings again before starting the engine.").into()));
            }
        }
        return Ok(Ok(()));
    }
    // Put the old values back into working memory.
    discard_input();
    let mut restored = true;
    for (i, page) in plan.pages.iter().enumerate() {
        restored = restored && write_differences(port, def, page, &plan.after[i], &plan.before[i])?;
    }
    restored = restored && read_pages(port, def, &plan.pages)?.as_ref() == Some(&plan.before);
    Ok(Err(tr(if restored {
        "The written values did not read back. The old ones were restored; nothing was burned."
    } else {
        "Writing failed and the old values may not be back. Switch the engine computer off and on before starting the engine."
    })
    .into()))
}

fn lost(e: std::io::Error) -> String {
    trf("Lost the connection: {}", &[&e])
}

const NO_ANSWER: &str = "Nothing answered. Check the port, the cable and that the engine computer has power.";

/// Keep asking for live values until told to stop or the answers dry up.
fn poll(
    stop: &AtomicBool,
    tx: &Sender<Event>,
    mut once: impl FnMut() -> std::io::Result<Option<(Sample, Flags)>>,
) -> Result<(), String> {
    let mut misses = 0;
    while !stop.load(Ordering::Relaxed) {
        match once().map_err(lost)? {
            Some(values) => {
                misses = 0;
                if tx.send(Event::Data(Box::new(values))).is_err() {
                    break;
                }
            }
            None => {
                misses += 1;
                if misses >= 8 {
                    return Err(tr("The engine computer stopped answering.").into());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}

fn speeduino_session(
    port: &mut (impl Read + Write),
    discard_input: impl Fn(),
    squirts: u32,
    stop: &AtomicBool,
    tx: &Sender<Event>,
) -> Result<(), String> {
    let (signature, asked_checked) = identify(port).map_err(lost)?.ok_or(NO_ANSWER)?;
    if !signature.to_ascii_lowercase().contains("speeduino") {
        return Err(trf("This says it is “{}”, not a Speeduino. Choose the right type.", &[&signature]));
    }
    discard_input();
    // Old firmware would read the checksum bytes as further commands, so wrapped
    // messages only go to versions known to understand them.
    let mut framing = if asked_checked || understands_checked(&signature) { Framing::Checked } else { Framing::Plain };
    if framing == Framing::Checked && live_values(port, framing).map_err(lost)?.is_none() {
        discard_input();
        framing = Framing::Plain;
    }
    let _ = tx.send(Event::Connected(signature));
    poll(stop, tx, || {
        let reading = live_values(port, framing)?;
        if reading.is_none() {
            discard_input();
        }
        Ok(reading.map(|r| (r.sample(squirts), r.flags())))
    })
}

/// The whole stretch of rusEFI's live block that is needed, in pieces.
fn rusefi_block(port: &mut (impl Read + Write), def: &Definition, length: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut block = Vec::with_capacity(length);
    while block.len() < length {
        let count = def.chunk.min(length - block.len());
        let request = rusefi::live_request(block.len(), count);
        match ask_within(port, Framing::Checked, &request, count, def.patience)? {
            Some(part) if part.len() == count => block.extend(part),
            _ => return Ok(None),
        }
    }
    Ok(Some(block))
}

fn rusefi_session(
    port: &mut (impl Read + Write),
    discard_input: impl Fn(),
    def: &Definition,
    stop: &AtomicBool,
    tx: &Sender<Event>,
    jobs: &Receiver<Job>,
) -> Result<(), String> {
    let mut signature = String::new();
    for _ in 0..3 {
        if let Some(bytes) = ask(port, Framing::Checked, &rusefi::signature_request(), 128).map_err(lost)? {
            signature = rusefi::clean_signature(&bytes);
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        discard_input();
    }
    if signature.is_empty() {
        return Err(NO_ANSWER.into());
    }
    // Positions differ between builds, so a near match would show wrong numbers.
    if signature != def.signature {
        return Err(trf(
            "The definition file does not match. The engine computer runs “{}”; the file is for “{}”.",
            &[&signature, &def.signature],
        ));
    }
    let _ = tx.send(Event::Connected(signature));
    let (logging, full) = (Cell::new(None::<usize>), Cell::new(false));
    let switch = |port: &mut _, message: &[u8]| ask_within(port, Framing::Checked, message, 0, def.patience);
    let result = poll(stop, tx, || {
        while let Ok(job) = jobs.try_recv() {
            discard_input();
            let done = match job {
                Job::FullLog(on) => {
                    full.set(on);
                    continue;
                }
                Job::Logger(which) => {
                    if let Some(old) = logging.take().and_then(|i| def.loggers.get(i)) {
                        switch(port, &old.stop)?;
                    }
                    let Some(new) = which.and_then(|i| def.loggers.get(i)) else { continue };
                    if switch(port, &new.start)?.is_none() {
                        Event::Commanded(Err(tr("The engine computer did not confirm the command.").into()))
                    } else {
                        logging.set(which);
                        continue;
                    }
                }
                Job::ReadPages(pages) => Event::Pages(
                    read_pages(port, def, &pages)?.ok_or_else(|| tr("The engine computer's memory was not read in full.").into()),
                ),
                Job::Burn(plan) => Event::Burned(burn(port, &discard_input, def, &plan)?),
                Job::Command { bytes, still } => Event::Commanded(command(port, def, &bytes, still)?),
            };
            let _ = tx.send(done);
        }
        if let Some(l) = logging.get().and_then(|i| def.loggers.get(i)) {
            // "Nothing ready yet" comes back as an error status.
            if let Some(data) = ask_within(port, Framing::Checked, &l.read, 1, def.patience)? {
                let _ = tx.send(Event::Teeth(data));
            }
        }
        let length = if full.get() { def.full_needed() } else { def.needed() };
        let block = rusefi_block(port, def, length)?;
        if let Some(b) = block.as_ref().filter(|_| full.get()) {
            let _ = tx.send(Event::Full(def.full_row(b)));
        }
        let values = block.and_then(|b| def.decode(&b));
        if values.is_none() {
            discard_input();
        }
        Ok(values)
    });
    if let Some(l) = logging.get().and_then(|i| def.loggers.get(i)) {
        let _ = switch(port, &l.stop);
    }
    result
}

/// A connection running on its own thread.
pub struct Link {
    pub port: String,
    pub signature: Option<String>,
    rx: Receiver<Event>,
    jobs: Sender<Job>,
    stop: Arc<AtomicBool>,
    last_data: Option<Instant>,
}

/// Open a port without leaving a kernel lock on it. `TIOCEXCL` stays for as
/// long as anything holds the port open, and `rfcomm` always holds a Bluetooth
/// one, so a closed or killed app would leave it "busy" until the adapter was
/// replugged. The advisory lock that remains goes away with the program.
#[cfg(unix)]
fn open_port(name: &str) -> serialport::Result<Box<dyn serialport::SerialPort>> {
    let mut port = serialport::new(name, BAUD).timeout(Duration::from_millis(60)).open_native()?;
    port.set_exclusive(false)?;
    Ok(Box::new(port))
}

#[cfg(not(unix))]
fn open_port(name: &str) -> serialport::Result<Box<dyn serialport::SerialPort>> {
    serialport::new(name, BAUD).timeout(Duration::from_millis(60)).open()
}

/// Lower DTR and RTS, then raise them, as the original does on opening a port
/// (MECHANICS.md, "Serial port"). A port without these lines is left as it is.
fn pulse_control_lines(port: &mut dyn serialport::SerialPort) {
    for on in [false, true] {
        let _ = port.write_request_to_send(on);
        let _ = port.write_data_terminal_ready(on);
    }
}

impl Link {
    /// `squirts` is only used to work out a Speeduino's injector duty.
    pub fn open(port_name: &str, board: Board, squirts: u32) -> Link {
        let (tx, rx) = channel();
        let (jobs, inbox) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let name = port_name.to_string();
        std::thread::spawn(move || {
            let mut port = match open_port(&name) {
                Ok(port) => port,
                Err(e) => {
                    let _ = tx.send(Event::Unopened(open_error(&name, &e.to_string())));
                    return;
                }
            };
            let result = (|| {
                pulse_control_lines(port.as_mut());
                // Many boards restart when the port opens; give them time.
                for _ in 0..20 {
                    if flag.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let spare = port.try_clone().map_err(|e| trf("Could not use {}: {}", &[&name, &e]))?;
                let discard = move || {
                    let _ = spare.clear(serialport::ClearBuffer::Input);
                };
                discard();
                match board {
                    Board::Speeduino => speeduino_session(&mut port, discard, squirts, &flag, &tx),
                    Board::Rusefi(def) => rusefi_session(&mut port, discard, &def, &flag, &tx, &inbox),
                }
            })();
            if let Err(e) = result {
                let _ = tx.send(Event::Failed(e));
            }
        });
        Link { port: port_name.to_string(), signature: None, rx, jobs, stop, last_data: None }
    }

    /// Ask a rusEFI for its pages, or to burn; the answer arrives as an event.
    pub fn send(&self, job: Job) -> bool {
        self.jobs.send(job).is_ok()
    }

    pub fn next_event(&mut self) -> Option<Event> {
        let e = self.rx.try_recv().ok()?;
        match &e {
            Event::Connected(s) => self.signature = Some(s.clone()),
            Event::Data(_) => self.last_data = Some(Instant::now()),
            Event::Pages(_) | Event::Burned(_) | Event::Commanded(_) | Event::Teeth(_) | Event::Full(_) | Event::Failed(_) | Event::Unopened(_) => {}
        }
        Some(e)
    }

    /// True while values are still arriving.
    pub fn fresh(&self) -> bool {
        self.last_data.is_some_and(|t| t.elapsed() < Duration::from_millis(1500))
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn open_error(name: &str, why: &str) -> String {
    let lower = why.to_ascii_lowercase();
    if lower.contains("busy") || lower.contains("lock") {
        trf("{} is busy: close other programs using it, or replug the adapter.", &[&name])
    } else if lower.contains("permission") {
        trf("Not allowed to use {}. On Linux your user account must be in the “dialout” group.", &[&name])
    } else {
        trf("Could not open {}: {}", &[&name, &why])
    }
}

/// Serial ports on this computer, USB ones first.
pub fn ports() -> Vec<String> {
    let mut names: Vec<String> = serialport::available_ports()
        .map(|list| list.into_iter().map(|p| p.port_name).collect())
        .unwrap_or_default();
    // Built-in ttyS ports are nearly always empty sockets.
    let built_in = |n: &str| n.contains("ttyS");
    names.sort_by_key(|n| (built_in(n), n.clone()));
    names
}

/// Those of the serial ports that are USB devices.
pub fn usb_ports() -> Vec<String> {
    let list = serialport::available_ports().unwrap_or_default();
    let usb = list.into_iter().filter(|p| matches!(p.port_type, serialport::SerialPortType::UsbPort(_)));
    usb.map(|p| p.port_name).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn block() -> Vec<u8> {
        let mut d = vec![0u8; LIVE_LEN];
        d[2] = 0b0000_1001; // running, warming up
        d[4..6].copy_from_slice(&62u16.to_le_bytes());
        d[6] = 65;
        d[7] = 110;
        d[9] = 141;
        d[10] = 138;
        d[11] = 103;
        d[13] = 112;
        d[14..16].copy_from_slice(&2450u16.to_le_bytes());
        d[16] = 50;
        d[19] = 74;
        d[20] = 147;
        d[21..23].copy_from_slice(&3250u16.to_le_bytes());
        d[24] = (-4i8) as u8;
        d[25] = 37;
        d
    }

    /// Stands in for the engine computer and notes everything it was sent.
    struct Fake {
        checked: bool,
        reply: VecDeque<u8>,
        asked: Vec<u8>,
    }

    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let request = if self.checked {
                if b.len() < 7 {
                    return Ok(b.len()); // a plain request: newer mode stays silent
                }
                &b[2..b.len() - 4]
            } else if b[0] == 0 {
                return Ok(b.len()); // a checked request: older firmware stays silent
            } else {
                b
            };
            self.asked.push(request[0]);
            let data = match request[0] {
                b'Q' => b"speeduino 202402".to_vec(),
                b'r' => block(),
                other => panic!("unexpected command {other}"),
            };
            if self.checked {
                let mut body = vec![0u8];
                body.extend(data);
                self.reply.extend((body.len() as u16).to_be_bytes());
                self.reply.extend(body.iter());
                self.reply.extend(crc32(&body).to_be_bytes());
            } else {
                if request[0] == b'r' {
                    self.reply.extend([b'r', 0x30]);
                }
                self.reply.extend(data);
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.reply.is_empty() {
                std::thread::sleep(Duration::from_millis(5));
                return Err(ErrorKind::TimedOut.into());
            }
            let n = buf.len().min(self.reply.len());
            for slot in &mut buf[..n] {
                *slot = self.reply.pop_front().unwrap_or_default();
            }
            Ok(n)
        }
    }

    #[test]
    fn checksum_matches_the_standard() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn only_newer_firmware_gets_wrapped_messages() {
        assert!(understands_checked("speeduino 202402"));
        assert!(understands_checked("speeduino 202501-dev"));
        assert!(!understands_checked("speeduino 201905"));
        assert!(!understands_checked("speeduino"));
    }

    #[test]
    fn values_are_decoded() {
        let r = Reading::parse(&block()).unwrap();
        assert_eq!((r.rpm, r.map, r.clt, r.iat), (2450.0, 62.0, 70.0, 25.0));
        assert_eq!((r.batt, r.afr, r.afr_target, r.pw_ms), (14.1, 13.8, 14.7, 3.25));
        assert_eq!((r.advance, r.tps, r.ve, r.accel), (-4.0, 18.5, 74.0, 100.0));
        assert!(r.flags().running && r.flags().warmup && !r.flags().cranking);
        assert!(Reading::parse(&block()[..10]).is_none());
    }

    #[test]
    fn talks_to_both_firmware_styles_and_only_reads() {
        for checked in [true, false] {
            let mut fake = Fake { checked, reply: VecDeque::new(), asked: vec![] };
            assert_eq!(identify(&mut fake).unwrap(), Some(("speeduino 202402".into(), checked)));
            let framing = if checked { Framing::Checked } else { Framing::Plain };
            let got = live_values(&mut fake, framing).unwrap();
            assert_eq!(got, Reading::parse(&block()), "checked = {checked}");
            assert!(fake.asked.iter().all(|c| matches!(c, b'Q' | b'r')));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_delivers_readings_over_a_serial_port() {
        use serialport::{SerialPort, TTYPort};
        let (mut board, mut far_end) = TTYPort::pair().unwrap();
        far_end.set_exclusive(false).unwrap();
        board.set_timeout(Duration::from_millis(20)).unwrap();
        let name = far_end.name().unwrap();
        // Free the far end so that the app can open it like any other port.
        drop(far_end);
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let emulator = std::thread::spawn(move || {
            let mut fake = Fake { checked: false, reply: VecDeque::new(), asked: vec![] };
            let mut buf = [0u8; 64];
            while !finished.load(Ordering::Relaxed) {
                let Ok(n @ 1..) = board.read(&mut buf) else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                // Plain "Q" and wrapped "r", as current firmware accepts.
                fake.checked = n > 1;
                fake.write_all(&buf[..n]).unwrap();
                let answer: Vec<u8> = fake.reply.drain(..).collect();
                board.write_all(&answer).unwrap();
            }
            fake.asked
        });

        let mut link = Link::open(&name, Board::Speeduino, 2);
        let started = Instant::now();
        let mut reading = None;
        while reading.is_none() && started.elapsed() < Duration::from_secs(10) {
            match link.next_event() {
                Some(Event::Data(values)) => reading = Some(values.0),
                Some(Event::Failed(why) | Event::Unopened(why)) => panic!("{why}"),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let expected = Reading::parse(&block()).unwrap().sample(2);
        let bits = |s: Sample| s.0.map(f32::to_bits);
        assert_eq!(reading.map(bits), Some(bits(expected)));
        assert!(link.fresh());
        assert_eq!(link.signature.as_deref(), Some("speeduino 202402"));
        done.store(true, Ordering::Relaxed);
        drop(link);
        let asked = emulator.join().unwrap();
        assert!(asked.iter().all(|c| matches!(c, b'Q' | b'r')), "only reading commands may be sent");
    }

    /// A Bluetooth port is held open by `rfcomm` all the while, so a lock the
    /// app leaves behind when it is closed or killed would stay on it.
    #[cfg(unix)]
    #[test]
    fn no_lock_is_left_on_a_port_something_else_keeps_open() {
        use serialport::{SerialPort, TTYPort};
        use std::os::unix::fs::OpenOptionsExt;
        let (_board, mut far_end) = TTYPort::pair().unwrap();
        far_end.set_exclusive(false).unwrap();
        let name = far_end.name().unwrap();
        let open = || std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOCTTY).open(&name);
        // Held as `rfcomm` holds it: open, with no lock of its own.
        let _holder = open().unwrap();
        drop(far_end);
        let link = Link::open(&name, Board::Speeduino, 2);
        std::thread::sleep(Duration::from_millis(500));
        let another = open();
        assert!(another.is_ok(), "the port stayed locked: {another:?}");
        drop(link);
    }

    /// Stands in for a rusEFI board on the far side of a pseudo serial port.
    #[cfg(unix)]
    fn rusefi_round_trip(signature: &'static str) -> (Result<Sample, String>, Vec<u8>) {
        use crate::rusefi::tests::{block, INI};
        use serialport::{SerialPort, TTYPort};
        let (mut board, mut far_end) = TTYPort::pair().unwrap();
        far_end.set_exclusive(false).unwrap();
        board.set_timeout(Duration::from_millis(20)).unwrap();
        let name = far_end.name().unwrap();
        drop(far_end);
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let emulator = std::thread::spawn(move || {
            let mut asked = vec![];
            let mut got = Vec::new();
            let mut buf = [0u8; 64];
            while !finished.load(Ordering::Relaxed) {
                let Ok(n @ 1..) = board.read(&mut buf) else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                got.extend_from_slice(&buf[..n]);
                while got.len() >= 2 {
                    let len = u16::from_be_bytes([got[0], got[1]]) as usize;
                    if got.len() < len + 6 {
                        break;
                    }
                    let request = got[2..2 + len].to_vec();
                    assert_eq!(got[2 + len..len + 6], crc32(&request).to_be_bytes());
                    got.drain(..len + 6);
                    asked.push(request[0]);
                    let mut body = vec![0u8];
                    match request[0] {
                        b'S' => body.extend(signature.bytes().chain([0])),
                        b'O' => {
                            let at = u16::from_le_bytes([request[1], request[2]]) as usize;
                            let count = u16::from_le_bytes([request[3], request[4]]) as usize;
                            body.extend(&block()[at..at + count]);
                        }
                        other => panic!("unexpected command {other}"),
                    }
                    let mut reply = (body.len() as u16).to_be_bytes().to_vec();
                    reply.extend(&body);
                    reply.extend(crc32(&body).to_be_bytes());
                    board.write_all(&reply).unwrap();
                }
            }
            asked
        });

        let def = Arc::new(Definition::parse(INI).unwrap());
        let mut link = Link::open(&name, Board::Rusefi(def), 2);
        let started = Instant::now();
        let mut result = None;
        while result.is_none() && started.elapsed() < Duration::from_secs(10) {
            match link.next_event() {
                Some(Event::Data(values)) => result = Some(Ok(values.0)),
                Some(Event::Failed(why) | Event::Unopened(why)) => result = Some(Err(why)),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        done.store(true, Ordering::Relaxed);
        drop(link);
        (result.expect("no answer in time"), emulator.join().unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn a_rusefi_link_delivers_readings_and_only_reads() {
        let (result, asked) = rusefi_round_trip("rusEFI test.1.2.3");
        assert_eq!(result.unwrap().get(Ch::Rpm), 3100.0);
        // 104 bytes in pieces of 64.
        assert_eq!(asked[..3], *b"SOO");
        assert!(asked.iter().all(|c| matches!(c, b'S' | b'O')));
    }

    #[cfg(unix)]
    #[test]
    fn a_wrong_definition_file_is_refused() {
        let (result, asked) = rusefi_round_trip("rusEFI other.9.9.9");
        assert!(result.err().is_some_and(|why| why.contains("does not match")));
        assert_eq!(asked, b"S");
    }

    /// A rusEFI with one memory page, answering the burn commands.
    #[cfg(unix)]
    pub(crate) struct Memory {
        pub(crate) ram: Vec<u8>,
        pub(crate) flash: Vec<u8>,
        rpm: u16,
        /// Writes are acknowledged but lost.
        deaf: usize,
        asked: Vec<u8>,
    }

    /// Serve a `Memory` on a pseudo serial port until `done` is set.
    #[cfg(unix)]
    pub(crate) fn fake_rusefi(
        start: Vec<u8>,
        rpm: u16,
        deaf: usize,
    ) -> (String, Arc<AtomicBool>, std::thread::JoinHandle<Memory>) {
        use crate::rusefi::tests::block;
        use serialport::{SerialPort, TTYPort};
        let (mut board, mut far_end) = TTYPort::pair().unwrap();
        far_end.set_exclusive(false).unwrap();
        board.set_timeout(Duration::from_millis(20)).unwrap();
        let name = far_end.name().unwrap();
        drop(far_end);
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let mut m = Memory { ram: start.clone(), flash: start, rpm, deaf, asked: vec![] };
        let emulator = std::thread::spawn(move || {
            let mut got = Vec::new();
            let mut buf = [0u8; 256];
            while !finished.load(Ordering::Relaxed) {
                let Ok(n @ 1..) = board.read(&mut buf) else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                got.extend_from_slice(&buf[..n]);
                while got.len() >= 2 {
                    let len = u16::from_be_bytes([got[0], got[1]]) as usize;
                    if got.len() < len + 6 {
                        break;
                    }
                    let q = got[2..2 + len].to_vec();
                    got.drain(..len + 6);
                    m.asked.push(q[0]);
                    let pair = |i: usize| u16::from_le_bytes([q[i], q[i + 1]]) as usize;
                    let mut body = vec![0u8];
                    match q[0] {
                        b'S' => body.extend(b"rusEFI test.1.2.3\0"),
                        b'O' => {
                            let mut live = block();
                            live[4..6].copy_from_slice(&m.rpm.to_le_bytes());
                            body.extend(&live[pair(1)..pair(1) + pair(3)]);
                        }
                        b'R' => body.extend(&m.ram[pair(3)..pair(3) + pair(5)]),
                        b'C' => {
                            assert_eq!(q.len(), 7 + pair(5));
                            if m.deaf > 0 {
                                m.deaf -= 1;
                            } else {
                                m.ram[pair(3)..pair(3) + pair(5)].copy_from_slice(&q[7..]);
                            }
                        }
                        b'Z' => assert_eq!(q, [b'Z', 0, 0x13, 0, 1]),
                        b'l' if q[1] == 3 => body.extend([0, 0, 0, 1, 0, 0, 0x03, 0xE8].repeat(250)),
                        b'l' => {}
                        b'B' => {
                            m.flash = m.ram.clone();
                            body[0] = 4;
                        }
                        other => panic!("unexpected command {other}"),
                    }
                    let mut reply = (body.len() as u16).to_be_bytes().to_vec();
                    reply.extend(&body);
                    reply.extend(crc32(&body).to_be_bytes());
                    board.write_all(&reply).unwrap();
                }
            }
            m
        });
        (name, done, emulator)
    }

    #[cfg(unix)]
    fn burn_round(rpm: u16, deaf: usize) -> (Result<(), String>, Memory) {
        use crate::rusefi::tests::INI;
        let (name, done, emulator) = fake_rusefi((0..1500).map(|i| i as u8).collect(), rpm, deaf);
        let def = Arc::new(Definition::parse(INI).unwrap());
        let mut link = Link::open(&name, Board::Rusefi(def), 2);
        let pages = vec![Page { index: 0, id: [0, 0], size: 1500 }];
        let started = Instant::now();
        let mut result = None;
        while result.is_none() && started.elapsed() < Duration::from_secs(15) {
            match link.next_event() {
                Some(Event::Connected(_)) => assert!(link.send(Job::ReadPages(pages.clone()))),
                Some(Event::Pages(read)) => {
                    let before = read.unwrap();
                    let mut after = before.clone();
                    after[0][3] ^= 0xFF;
                    after[0][600..1400].fill(7);
                    let plan = Plan { pages: pages.clone(), before, after, changes: vec![] };
                    link.send(Job::Burn(Box::new(plan)));
                }
                Some(Event::Burned(r)) => result = Some(r),
                Some(Event::Failed(why) | Event::Unopened(why)) => panic!("{why}"),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        done.store(true, Ordering::Relaxed);
        drop(link);
        (result.expect("no answer in time"), emulator.join().unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn a_burn_writes_checks_and_then_burns() {
        let (result, m) = burn_round(0, 0);
        assert_eq!(result, Ok(()));
        assert_eq!((m.flash[3], m.flash[2], m.flash[599], m.flash[600]), (3 ^ 0xFF, 2, 599u16 as u8, 7));
        assert_eq!((m.flash[1399], m.flash[1400]), (7, 1400u16 as u8));
        assert_eq!(m.asked.iter().filter(|c| **c == b'B').count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_turning_engine_is_never_written_to() {
        let (result, m) = burn_round(900, 0);
        assert!(result.is_err());
        assert!(!m.asked.iter().any(|c| matches!(c, b'C' | b'B')));
    }

    #[cfg(unix)]
    #[test]
    fn a_write_that_does_not_read_back_is_undone_and_not_burned() {
        let start: Vec<u8> = (0..1500).map(|i| i as u8).collect();
        let (result, m) = burn_round(0, 1);
        assert!(result.is_err());
        assert!(!m.asked.contains(&b'B'));
        assert_eq!((m.ram, m.flash), (start.clone(), start));
    }

    #[cfg(unix)]
    #[test]
    fn a_test_command_waits_for_a_stopped_engine() {
        use crate::rusefi::tests::INI;
        for (rpm, still, sent) in [(0, true, true), (900, true, false), (900, false, true)] {
            let (name, done, emulator) = fake_rusefi(vec![0; 8], rpm, 0);
            let mut link = Link::open(&name, Board::Rusefi(Arc::new(Definition::parse(INI).unwrap())), 2);
            let started = Instant::now();
            let mut result = None;
            while result.is_none() && started.elapsed() < Duration::from_secs(15) {
                match link.next_event() {
                    Some(Event::Connected(_)) => {
                        assert!(link.send(Job::Command { bytes: vec![b'Z', 0, 0x13, 0, 1], still }));
                    }
                    Some(Event::Commanded(r)) => result = Some(r),
                    _ => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            done.store(true, Ordering::Relaxed);
            drop(link);
            let asked = emulator.join().unwrap().asked;
            assert_eq!(result.expect("no answer").is_ok(), sent);
            assert_eq!(asked.contains(&b'Z'), sent);
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_trigger_logger_is_started_read_and_stopped() {
        use crate::rusefi::tests::INI;
        let ini = format!(
            "{INI}[LoggerDefinition]\n loggerDef = c, \"C\", composite\n startCommand = \"l\\x01\"\n stopCommand = \"l\\x02\"\n dataReadCommand = \"l\\x03\"\n recordDef = 0, 0, 8\n recordField = refTime, \"T\", 0, 32, 0.001, \"ms\"\n[Datalog]\n entry = RPMValue, \"RPM\", int, \"%d\"\n"
        );
        let def = Arc::new(Definition::parse(&ini).unwrap());
        assert_eq!((def.loggers.len(), def.log_names.clone()), (1, vec!["RPM".to_string()]));
        let (name, done, emulator) = fake_rusefi(vec![0; 8], 900, 0);
        let mut link = Link::open(&name, Board::Rusefi(def), 2);
        let started = Instant::now();
        let (mut teeth, mut row) = (None, None);
        while (teeth.is_none() || row.is_none()) && started.elapsed() < Duration::from_secs(15) {
            match link.next_event() {
                Some(Event::Connected(_)) => {
                    link.send(Job::FullLog(true));
                    link.send(Job::Logger(Some(0)));
                }
                Some(Event::Teeth(data)) => teeth = Some(data.len()),
                Some(Event::Full(values)) => row = Some(values),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        drop(link);
        std::thread::sleep(Duration::from_millis(500));
        done.store(true, Ordering::Relaxed);
        let asked = emulator.join().unwrap().asked;
        assert_eq!((teeth, row), (Some(2000), Some(vec![900.0])));
        assert!(asked.iter().filter(|c| **c == b'l').count() >= 3, "start, read, stop");
    }
}
