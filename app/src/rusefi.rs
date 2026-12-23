//! rusEFI support. The positions of the live values change between firmware
//! builds, so they are read from the definition file (`rusefi.ini`) that belongs
//! to the build, and the engine computer must report the same signature.
//!
//! The only messages built here are "who are you" (`S`) and "send your live
//! values" (`O`); those of a burn are in `ecu.rs`.

use crate::lang::{tr, trf};
use crate::channels::{Ch, Sample};
use crate::ecudef::{self, EcuDef};
use crate::sim::Flags;
use crate::trigger::{logger_line, LoggerDef};
use std::collections::HashMap;
use std::path::Path;

/// Values without which the gauges would be pointless.
const REQUIRED: [&str; 6] = ["RPMValue", "MAPValue", "TPSValue", "coolant", "intake", "VBatt"];

/// Every value the app looks at.
const WANTED: [&str; 32] = [
    "RPMValue",
    "MAPValue",
    "TPSValue",
    "coolant",
    "intake",
    "VBatt",
    "AFRValue",
    "lambdaValue",
    "targetAFR",
    "targetLambda",
    "stoichiometricRatio",
    "ignitionAdvanceCyl1",
    "correctedIgnitionAdvance",
    "actualLastInjection",
    "injectorDutyCycle",
    "currentVe",
    "Gego",
    "stftCorrection1",
    "running_coolantTemperatureCoefficient",
    "isAboveAccelThreshold",
    "fan1m_state",
    "hasKnockRecently",
    "fuelCutReason",
    "fuelCutReasonBlinker",
    "sparkCutReason",
    "sparkCutReasonBlinker",
    "dfcoActive",
    "veTableYAxis",
    "afrTableYAxis",
    "afrGasolineScale",
    "deltaTps",
    "sparkDwell",
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    U08,
    S08,
    U16,
    S16,
    U32,
    S32,
    F32,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "U08" => Kind::U08,
            "S08" => Kind::S08,
            "U16" => Kind::U16,
            "S16" => Kind::S16,
            "U32" => Kind::U32,
            "S32" => Kind::S32,
            "F32" => Kind::F32,
            _ => return None,
        })
    }
    fn size(self) -> usize {
        match self {
            Kind::U08 | Kind::S08 => 1,
            Kind::U16 | Kind::S16 => 2,
            _ => 4,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Field {
    kind: Kind,
    offset: usize,
    scale: f32,
    translate: f32,
    /// For on/off and small coded values: first and last bit.
    bits: Option<(u32, u32)>,
}

impl Field {
    fn read(&self, block: &[u8]) -> Option<f32> {
        let b = block.get(self.offset..self.offset + self.kind.size())?;
        let mut four = [0u8; 4];
        four[..b.len()].copy_from_slice(b);
        let raw = u32::from_le_bytes(four);
        if let Some((lo, hi)) = self.bits {
            let mask = u32::MAX >> (31 - (hi - lo));
            return Some(((raw >> lo) & mask) as f32);
        }
        let v = match self.kind {
            Kind::U08 | Kind::U16 | Kind::U32 => raw as f32,
            Kind::S08 => raw as u8 as i8 as f32,
            Kind::S16 => raw as u16 as i16 as f32,
            Kind::S32 => raw as i32 as f32,
            Kind::F32 => f32::from_bits(raw),
        };
        // The definition files' own formula.
        Some((v + self.translate) * self.scale)
    }
}

#[derive(Debug)]
pub struct Definition {
    pub signature: String,
    /// Largest number of bytes to ask for at once.
    pub chunk: usize,
    /// How long to wait for a piece of the live block.
    pub patience: std::time::Duration,
    fields: HashMap<&'static str, Field>,
    /// Every value in the live block, for the indicator lights.
    all: HashMap<String, Field>,
    /// The definition's own first screen.
    pub front: EcuDef,
    /// Bytes of the live block the lights look at.
    lamp_bytes: usize,
    pub loggers: Vec<LoggerDef>,
    /// Names, units and places of the channels a full log records.
    pub log_names: Vec<String>,
    pub log_units: Vec<String>,
    log_fields: Vec<Field>,
}

/// Split a definition line at commas, leaving quoted text alone and dropping
/// any comment.
fn fields_of(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            ';' if !quoted => break,
            _ => {
                if let Some(last) = out.last_mut() {
                    last.push(c);
                }
            }
        }
    }
    out.iter().map(|s| s.trim().to_string()).collect()
}

fn parse_field(parts: &[String]) -> Option<Field> {
    let kind = Kind::parse(parts.get(1)?)?;
    let offset: usize = parts.get(2)?.parse().ok().filter(|o| *o < 65_000)?;
    match parts.first()?.as_str() {
        "scalar" => {
            // Short rows stop after the offset: the value is used as it is.
            let number = |i: usize, unsaid: f32| parts.get(i).map_or(Some(unsaid), |p| p.parse().ok());
            Some(Field { kind, offset, scale: number(4, 1.0)?, translate: number(5, 0.0)?, bits: None })
        }
        "bits" => {
            let (lo, hi) = parts.get(3)?.strip_prefix('[')?.strip_suffix(']')?.split_once(':')?;
            let (lo, hi): (u32, u32) = (lo.trim().parse().ok()?, hi.trim().parse().ok()?);
            (lo <= hi && hi < 32).then_some(Field { kind, offset, scale: 1.0, translate: 0.0, bits: Some((lo, hi)) })
        }
        _ => None,
    }
}

impl Definition {
    pub fn parse(text: &str) -> Result<Definition, String> {
        let mut signature = String::new();
        let mut chunk = 1024;
        let mut patience = std::time::Duration::from_millis(400);
        let mut section = "";
        let mut fields = HashMap::new();
        let mut all = HashMap::new();
        let mut loggers = vec![];
        let mut units: HashMap<String, String> = HashMap::new();
        let mut listed: Vec<(String, String)> = vec![];
        for line in text.lines().map(str::trim) {
            if line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                section = line.split(']').next().unwrap_or("").trim_start_matches('[');
                continue;
            }
            let Some((name, value)) = line.split_once('=') else { continue };
            let name = name.trim();
            let parts = fields_of(value);
            match name {
                "signature" if signature.is_empty() => signature = parts[0].clone(),
                "blockingFactor" => chunk = parts[0].parse().unwrap_or(chunk),
                "blockReadTimeout" => patience = parts[0].parse().map_or(patience, std::time::Duration::from_millis),
                "endianness" if parts[0] != "little" => return Err(tr("This definition file is not for rusEFI.").into()),
                _ if section == "LoggerDefinition" => logger_line(&mut loggers, name, &parts),
                "entry" if section == "Datalog" => {
                    if let Some(label) = parts.get(1) {
                        let label = if label.starts_with('{') || label.is_empty() { &parts[0] } else { label };
                        listed.push((parts[0].clone(), label.clone()));
                    }
                }
                _ if section == "OutputChannels" => {
                    let unit = parts.get(if parts[0] == "bits" { 4 } else { 3 });
                    if let Some(u) = unit.filter(|u| !u.starts_with('{') && !u.starts_with('[')) {
                        units.insert(name.to_string(), u.clone());
                    }
                    if let Some(f) = parse_field(&parts) {
                        all.insert(name.to_string(), f);
                        if let Some(key) = WANTED.iter().find(|w| **w == name) {
                            fields.insert(*key, f);
                        }
                    }
                }
                _ => {}
            }
        }
        if !signature.starts_with("rusEFI") || REQUIRED.iter().any(|r| !fields.contains_key(r)) {
            return Err(tr("This is not a rusEFI definition file (usually called rusefi.ini).").into());
        }
        let front = EcuDef::parse(text, &[]).unwrap_or_default();
        // Note which values the lights ask for, so that enough of the block is read.
        let end = std::cell::Cell::new(0);
        for light in &front.indicators {
            ecudef::eval(&light.expr, &|n| {
                let f = all.get(n)?;
                end.set(end.get().max(f.offset + f.kind.size()));
                Some(0.0)
            });
        }
        let lamp_bytes = end.get();
        let (mut log_names, mut log_units, mut log_fields) = (vec![], vec![], vec![]);
        for (channel, label) in listed {
            if let Some(f) = all.get(&channel) {
                log_fields.push(*f);
                log_names.push(label.replace(['\t', '\n'], " "));
                log_units.push(units.get(&channel).cloned().unwrap_or_default());
            }
        }
        loggers.retain(LoggerDef::usable);
        Ok(Definition {
            signature,
            chunk: chunk.clamp(64, 1024),
            patience,
            fields,
            all,
            front,
            lamp_bytes,
            loggers,
            log_names,
            log_units,
            log_fields,
        })
    }

    pub fn load(path: &Path) -> Result<Definition, String> {
        let bytes = std::fs::read(path).map_err(|e| trf("Could not open the file: {}", &[&e]))?;
        // Some of these files contain degree signs that are not valid UTF-8.
        Definition::parse(&String::from_utf8_lossy(&bytes))
    }

    /// How many bytes from the start of the live block are needed.
    pub fn needed(&self) -> usize {
        let values = self.fields.values().map(|f| f.offset + f.kind.size()).max().unwrap_or(0);
        values.max(self.lamp_bytes)
    }

    /// How much of the live block a full log needs.
    pub fn full_needed(&self) -> usize {
        self.log_fields.iter().map(|f| f.offset + f.kind.size()).max().unwrap_or(0).max(self.needed())
    }

    pub fn full_row(&self, block: &[u8]) -> Vec<f32> {
        self.log_fields.iter().map(|f| f.read(block).unwrap_or(f32::NAN)).collect()
    }

    /// Work out the indicator lights: which could be, and which are lit.
    fn lamps(&self, block: &[u8]) -> (u128, u128) {
        let (mut known, mut lit) = (0, 0);
        for (i, light) in self.front.indicators.iter().take(128).enumerate() {
            let value = ecudef::eval(&light.expr, &|n| self.all.get(n).and_then(|f| f.read(block)).map(f64::from));
            if let Some(v) = value {
                known |= 1 << i;
                lit |= u128::from(v != 0.0) << i;
            }
        }
        (known, lit)
    }

    /// Turn the live block into gauge values. Anything the firmware does not
    /// report is left as "not a number", which the gauges show as dashes.
    pub fn decode(&self, block: &[u8]) -> Option<(Sample, Flags)> {
        if block.len() < self.needed() {
            return None;
        }
        let get = |name: &str| self.fields.get(name).and_then(|f| f.read(block)).filter(|v| v.is_finite());
        let or_nan = |v: Option<f32>| v.unwrap_or(f32::NAN);

        let rpm = get("RPMValue")?;
        let map = get("MAPValue")?;
        let batt = get("VBatt")?;
        // Reject obvious line noise.
        if rpm > 30_000.0 || map > 1000.0 || batt > 40.0 {
            return None;
        }
        let stoich = get("stoichiometricRatio").filter(|v| *v > 1.0).unwrap_or(14.7);
        let from_lambda = |name: &str| get(name).filter(|v| *v > 0.0).map(|l| l * stoich);
        let ego = get("Gego").or_else(|| get("stftCorrection1").map(|v| 100.0 + v));
        let warmup = get("running_coolantTemperatureCoefficient").map(|v| v * 100.0);

        let mut s = Sample([f32::NAN; crate::channels::COUNT]);
        for (channel, value) in [
            (Ch::Rpm, rpm),
            (Ch::Map, map),
            (Ch::Batt, batt),
            (Ch::Tps, get("TPSValue")?),
            (Ch::Clt, get("coolant")?),
            (Ch::Iat, get("intake")?),
            (Ch::Afr, or_nan(get("AFRValue").filter(|v| *v > 0.0).or_else(|| from_lambda("lambdaValue")))),
            (Ch::AfrTarget, or_nan(get("targetAFR").filter(|v| *v > 0.0).or_else(|| from_lambda("targetLambda")))),
            (Ch::Advance, or_nan(get("ignitionAdvanceCyl1").or_else(|| get("correctedIgnitionAdvance")))),
            (Ch::Pw, or_nan(get("actualLastInjection"))),
            (Ch::Duty, or_nan(get("injectorDutyCycle"))),
            (Ch::Ve, or_nan(get("currentVe"))),
            (Ch::Ego, or_nan(ego)),
            (Ch::Warmup, or_nan(warmup)),
            (Ch::Dwell, or_nan(get("sparkDwell"))),
        ] {
            s.set(channel, value);
        }

        let on = |name: &str| get(name).is_some_and(|v| v != 0.0);
        let (lamps_known, lamps_lit) = self.lamps(block);
        // Codes 3 and 4 of the firmware's cut reasons are its two rev limits.
        let limited = |reason: &str, active: &str| on(active) && matches!(get(reason).map(|v| v as i32), Some(3 | 4));
        // There is no "running" light in the block, so it is judged by speed.
        let running = rpm >= 400.0;
        let flags = Flags {
            running,
            cranking: rpm > 0.0 && !running,
            warmup: running && warmup.is_some_and(|w| w > 100.5),
            accel: on("isAboveAccelThreshold"),
            rev_limit: limited("fuelCutReason", "fuelCutReasonBlinker") || limited("sparkCutReason", "sparkCutReasonBlinker"),
            fan: on("fan1m_state"),
            knock: on("hasKnockRecently"),
            closed_loop: running && ego.is_some_and(|e| (e - 100.0).abs() > 0.5),
            table_load: get("veTableYAxis"),
            target_load: get("afrTableYAxis"),
            gasoline_afr: get("afrGasolineScale").filter(|v| *v > 0.0),
            tps_change: get("deltaTps"),
            lamps_known,
            lamps_lit,
        };
        Some((s, flags))
    }
}

/// Signature replies end with a zero byte.
pub fn clean_signature(bytes: &[u8]) -> String {
    let text: String = bytes.iter().filter(|b| b.is_ascii_graphic() || **b == b' ').map(|&b| b as char).collect();
    text.trim().to_string()
}

pub fn signature_request() -> Vec<u8> {
    vec![b'S']
}

pub fn live_request(offset: usize, count: usize) -> Vec<u8> {
    let mut r = vec![b'O'];
    r.extend((offset as u16).to_le_bytes());
    r.extend((count as u16).to_le_bytes());
    r
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A tiny made-up definition in the same shape as a real one.
    pub const INI: &str = r#"
[TunerStudio]
    signature = "rusEFI test.1.2.3" ; a comment
[Constants]
    endianness = little
    blockingFactor = 64
[OutputChannels]
    ochGetCommand = "O%2o%2c"
    isTpsError = bits, U08, 1, [1:1]
    RPMValue = scalar, U16, 4, "RPM, fast", 1, 0
    coolant = scalar, S16, 6, "deg C", 0.01, 0
    intake = scalar, S16, 8, "deg C", 0.01, 0
    TPSValue = scalar, S16, 10, "%", 0.01, 0
    MAPValue = scalar, U16, 12, "kPa", 0.03333333333333333, 0
    VBatt = scalar, U16, 14, "V", 0.001, 0
    lambdaValue = scalar, U16, 16, "", 1.0E-4, 0
    ignitionAdvanceCyl1 = scalar, S16, 18, "deg", 0.02, 0
    fuelCutReason = scalar, S08, 20, "code", 1, 0
    fuelCutReasonBlinker = scalar, S08, 21, "", 1, 0
    fan1m_state = bits, U08, 22, [1:1]
    stftCorrection1 = scalar, F32, 100, "%", 100.0, -1.0
    coolantTemperature = { coolant * 2 }
"#;

    pub fn block() -> Vec<u8> {
        let mut d = vec![0u8; 104];
        let mut put = |at: usize, v: u16| d[at..at + 2].copy_from_slice(&v.to_le_bytes());
        put(4, 3100);
        put(6, 8550);
        put(8, (-500i16) as u16);
        put(10, 2250);
        put(12, 1800);
        put(14, 13900);
        put(16, 10000);
        put(18, 1400);
        d[20] = 3;
        d[21] = 1;
        d[22] = 0b10;
        d[100..104].copy_from_slice(&1.05f32.to_le_bytes());
        d
    }

    #[test]
    fn reads_positions_from_the_definition_file() {
        let def = Definition::parse(INI).unwrap();
        assert_eq!((def.signature.as_str(), def.chunk, def.needed()), ("rusEFI test.1.2.3", 64, 104));
        let (s, f) = def.decode(&block()).unwrap();
        let near = |c: Ch, v: f32| assert!((s.get(c) - v).abs() < 0.01, "{c:?} = {}", s.get(c));
        near(Ch::Rpm, 3100.0);
        near(Ch::Clt, 85.5);
        near(Ch::Iat, -5.0);
        near(Ch::Tps, 22.5);
        near(Ch::Map, 60.0);
        near(Ch::Batt, 13.9);
        near(Ch::Afr, 14.7);
        near(Ch::Advance, 28.0);
        near(Ch::Ego, 105.0);
        assert!(s.get(Ch::Pw).is_nan(), "values the firmware does not report stay empty");
        assert!(f.running && f.rev_limit && f.fan && !f.knock);
        assert!(def.decode(&block()[..50]).is_none());
    }

    #[test]
    fn other_files_are_refused() {
        assert!(Definition::parse("hello").is_err());
        assert!(Definition::parse(&INI.replace("rusEFI", "MS3")).is_err());
        assert!(Definition::parse(&INI.replace("RPMValue", "rpm")).is_err());
        assert!(Definition::parse(&INI.replace("little", "big")).is_err());
    }

    /// Run by hand against a downloaded file: `RUSEFI_INI=... cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn reads_a_real_definition_file() {
        let def = Definition::load(Path::new(&std::env::var("RUSEFI_INI").unwrap())).unwrap();
        println!("{} chunk {} needs {} bytes", def.signature, def.chunk, def.needed());
        let missing: Vec<_> = WANTED.iter().filter(|w| !def.fields.contains_key(*w)).collect();
        println!("missing: {missing:?}");
        assert!(def.decode(&vec![0; def.needed()]).is_some());
    }
}
