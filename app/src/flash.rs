//! Turning an open tune into the bytes of a rusEFI's memory pages. The pages
//! read from the engine computer are the starting point, and only settings
//! whose value differs from the file's are touched.

use crate::ecudef::{Class, Constant, Store};
use crate::lang::{tr, trf};
use crate::msq::{self, Value};
use crate::tunefile::TuneFile;

/// One memory page that can be burned.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Position in the definition's page list, from nought.
    pub index: usize,
    pub id: [u8; 2],
    pub size: usize,
}

/// What a burn would do.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub pages: Vec<Page>,
    /// The engine computer's pages as they were read.
    pub before: Vec<Vec<u8>>,
    /// The same pages with the file's values.
    pub after: Vec<Vec<u8>>,
    /// One line for each setting that changes.
    pub changes: Vec<String>,
}

/// The pages this app may write: those the definition has a burn command for.
pub fn pages(file: &TuneFile) -> Result<Vec<Page>, String> {
    let Some(def) = &file.def else { return Err(tr("Open the definition file of this tune first.").into()) };
    let out: Vec<Page> = def
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.burn && p.size > 0 && p.size <= 65_535)
        .map(|(index, p)| Page { index, id: p.id, size: p.size })
        .collect();
    if out.is_empty() {
        return Err(tr("This definition file says nothing about burning.").into());
    }
    Ok(out)
}

fn width(s: Store) -> usize {
    match s {
        Store::U08 | Store::S08 => 1,
        Store::U16 | Store::S16 => 2,
        _ => 4,
    }
}

fn get(page: &[u8], at: usize, store: Store) -> Option<f64> {
    let b = page.get(at..at + width(store))?;
    let mut four = [0u8; 4];
    four[..b.len()].copy_from_slice(b);
    let raw = u32::from_le_bytes(four);
    Some(match store {
        Store::U08 | Store::U16 | Store::U32 => f64::from(raw),
        Store::S08 => f64::from(raw as u8 as i8),
        Store::S16 => f64::from(raw as u16 as i16),
        Store::S32 => f64::from(raw as i32),
        Store::F32 => f64::from(f32::from_bits(raw)),
    })
}

fn put(page: &mut [u8], at: usize, store: Store, raw: f64) {
    let bytes = match store {
        Store::F32 => (raw as f32).to_le_bytes(),
        Store::S08 | Store::S16 | Store::S32 => (raw as i64 as u32).to_le_bytes(),
        _ => (raw as u32).to_le_bytes(),
    };
    page[at..at + width(store)].copy_from_slice(&bytes[..width(store)]);
}

/// A setting that lives in one of the pages being written.
struct Slot<'a> {
    entry: usize,
    name: &'a str,
    c: &'a Constant,
    page: usize,
    at: usize,
    scale: f64,
    translate: f64,
}

fn slots<'a>(file: &'a TuneFile, pages: &[Page]) -> Result<Vec<Slot<'a>>, String> {
    let def = file.def.as_ref().ok_or_else(|| tr("Open the definition file of this tune first.").to_string())?;
    let mut out = vec![];
    for (entry, e) in file.msq.entries.iter().enumerate() {
        if e.pc {
            continue;
        }
        let Some(c) = def.constants.get(&e.name) else { continue };
        let Some(at) = c.offset.filter(|_| c.saved) else { continue };
        let Some(page) = pages.iter().position(|p| p.index + 1 == c.page) else { continue };
        let length = match (c.class, c.store) {
            (Class::Text, _) => c.rows,
            (Class::Bits, Some(s)) => width(s),
            (_, Some(s)) => width(s) * c.cols * c.rows,
            (_, None) => continue,
        };
        if at + length > pages[page].size {
            return Err(trf("{}: does not fit in its memory page.", &[&e.name]));
        }
        let (scale, translate) = file.scale_of(c);
        if scale == 0.0 || !scale.is_finite() || !translate.is_finite() {
            return Err(trf("{}: cannot work out its scale.", &[&e.name]));
        }
        out.push(Slot { entry, name: &e.name, c, page, at, scale, translate });
    }
    Ok(out)
}

impl Slot<'_> {
    /// The value these bytes hold, in the file's terms.
    fn read(&self, page: &[u8]) -> Value {
        let c = self.c;
        match c.class {
            Class::Text => {
                let bytes = &page[self.at..self.at + c.rows];
                Value::Text(bytes.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect())
            }
            Class::Bits => {
                let (lo, hi) = c.bits;
                let word = c.store.and_then(|s| get(page, self.at, s)).unwrap_or(0.0) as i64 as u32;
                let raw = (word >> lo) & (u32::MAX >> (31 - (hi - lo)));
                match c.options.get(raw as usize) {
                    Some(o) => Value::Text(o.clone()),
                    None => Value::Numbers(vec![f64::from(raw) + c.bit_offset]),
                }
            }
            _ => {
                let store = c.store.unwrap_or(Store::U08);
                let n = (0..c.cols * c.rows)
                    .map(|i| {
                        let raw = get(page, self.at + i * width(store), store).unwrap_or(0.0);
                        ((raw + self.translate) * self.scale * 1e7).round() / 1e7
                    })
                    .collect();
                Value::Numbers(n)
            }
        }
    }

    /// Put `value` into the page, leaving alone whatever already says the same.
    /// Returns how many values were changed.
    fn write(&self, page: &mut [u8], value: &Value) -> Result<usize, String> {
        let c = self.c;
        let unfit = || trf("{}: the file's value cannot be stored in the engine computer.", &[&self.name]);
        match (c.class, value) {
            (Class::Text, Value::Text(t)) => {
                let plain = |s: &str| s.replace('\r', "");
                if matches!(self.read(page), Value::Text(now) if plain(&now) == plain(t)) {
                    return Ok(0);
                }
                let bytes: Vec<u8> = t.chars().map(|ch| u8::try_from(ch as u32)).collect::<Result<_, _>>().map_err(|_| unfit())?;
                if bytes.len() > c.rows {
                    return Err(unfit());
                }
                let slot = &mut page[self.at..self.at + c.rows];
                slot.fill(0);
                slot[..bytes.len()].copy_from_slice(&bytes);
                Ok(1)
            }
            (Class::Bits, _) => {
                let store = c.store.ok_or_else(unfit)?;
                let (lo, hi) = c.bits;
                let mask = u32::MAX >> (31 - (hi - lo));
                let word = get(page, self.at, store).ok_or_else(unfit)? as i64 as u32;
                let now = (word >> lo) & mask;
                let number = |v: f64| {
                    let raw = v - c.bit_offset;
                    (raw >= 0.0 && raw <= f64::from(mask) && raw.fract() == 0.0).then_some(raw as u32)
                };
                let wanted = match value {
                    Value::Text(t) if c.options.get(now as usize) == Some(t) => return Ok(0),
                    Value::Text(t) if t != "INVALID" => c
                        .options
                        .iter()
                        .position(|o| o == t)
                        .map(|i| i as u32)
                        .filter(|i| *i <= mask)
                        .or_else(|| t.parse().ok().and_then(number)),
                    Value::Numbers(n) if n.len() == 1 => number(n[0]),
                    _ => None,
                }
                .ok_or_else(unfit)?;
                if wanted == now {
                    return Ok(0);
                }
                put(page, self.at, store, f64::from((word & !(mask << lo)) | (wanted << lo)));
                Ok(1)
            }
            (_, Value::Numbers(n)) => {
                let store = c.store.ok_or_else(unfit)?;
                if n.len() != c.cols * c.rows {
                    return Err(unfit());
                }
                let mut changed = 0;
                for (i, &v) in n.iter().enumerate() {
                    let at = self.at + i * width(store);
                    let now = get(page, at, store).ok_or_else(unfit)?;
                    let raw = v / self.scale - self.translate;
                    let same = match store.range() {
                        Some((low, high)) => {
                            let raw = (raw + 0.5).floor();
                            // The file rounds to seven decimals.
                            let shown = (now + self.translate) * self.scale;
                            if (shown - v).abs() <= 1e-7 || raw == now {
                                true
                            } else if raw >= low && raw <= high {
                                put(page, at, store, raw);
                                false
                            } else {
                                return Err(unfit());
                            }
                        }
                        None => {
                            let shown = (now + self.translate) * self.scale;
                            let close = (shown - v).abs() <= v.abs() * 1e-6 + 1e-7;
                            if !close {
                                if !(raw as f32).is_finite() {
                                    return Err(unfit());
                                }
                                put(page, at, store, raw);
                            }
                            close
                        }
                    };
                    changed += usize::from(!same);
                }
                Ok(changed)
            }
            _ => Err(unfit()),
        }
    }
}

fn brief(v: &Value) -> String {
    match v {
        Value::Numbers(n) => n.first().map_or(String::new(), |&x| msq::number(x)),
        Value::Text(t) if t.chars().count() > 30 => format!("{}…", t.chars().take(30).collect::<String>()),
        Value::Text(t) => t.clone(),
    }
}

/// Work out what writing the file over `before` would change.
pub fn plan(file: &TuneFile, pages: Vec<Page>, before: Vec<Vec<u8>>) -> Result<Plan, String> {
    if before.len() != pages.len() || before.iter().zip(&pages).any(|(b, p)| b.len() != p.size) {
        return Err(tr("The engine computer's memory was not read in full.").into());
    }
    let slots = slots(file, &pages)?;
    let mut after = before.clone();
    let mut changes = vec![];
    for s in &slots {
        let value = &file.msq.entries[s.entry].value;
        let changed = s.write(&mut after[s.page], value)?;
        if changed == 0 {
            continue;
        }
        changes.push(match s.c.class {
            Class::Array => trf("{}: {} values", &[&s.name, &changed]),
            _ => format!("{}: {} → {}", s.name, brief(&s.read(&before[s.page])), brief(value)),
        });
    }
    // Two settings may share bytes; then the file contradicts itself.
    for s in &slots {
        if s.write(&mut after[s.page].clone(), &file.msq.entries[s.entry].value)? != 0 {
            return Err(trf("{}: shares memory with another setting that says otherwise.", &[&s.name]));
        }
    }
    Ok(Plan { pages, before, after, changes })
}

/// The open tune with the engine computer's present values in it, as a
/// `.msq` to go back to.
pub fn backup(file: &TuneFile, plan: &Plan, author: &str, date: &str) -> Result<Vec<u8>, String> {
    let mut copy = msq::Msq::parse(&file.msq.to_bytes(author, date))?;
    for s in slots(file, &plan.pages)? {
        let name = s.name;
        if let Some(i) = copy.index(name) {
            copy.entries[i].value = s.read(&plan.before[s.page]);
        }
    }
    Ok(copy.to_bytes(author, date))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecudef::EcuDef;

    const INI: &str = r#"
[TunerStudio]
signature = "rusEFI test.1.2.3"
[Constants]
pageIdentifier = "\x00\x00", "\x00\x01"
pageSize = 32, 8
burnCommand = "B%2i", ""
page = 1
limit = scalar, U16, 0, "rpm", 1, 0, 0, 20000, 0
trim = scalar, S08, 2, "%", 0.5, 0, -50, 50, 1
mode = bits, U08, 3, [0:1], "off", "on", "auto", "INVALID"
flag = bits, U08, 3, [2:2], "no", "yes"
map = array, U08, 4, [2x2], "ms", 0.1, 0, 0, 25, 1
gain = scalar, F32, 8, "", 1, 0, -100, 100, 3
name = string, ASCII, 12, 8
alias = scalar, U16, 0, "rpm", 1, 0, 0, 20000, 0, noMsqSave
page = 2
other = scalar, U16, 0, "", 1, 0, 0, 100, 0
"#;

    const TUNE: &str = r#"<?xml version="1.0" encoding="ISO-8859-1"?>
<msq xmlns="http://www.msefi.com/:msq">
<versionInfo fileFormat="5.0" nPages="2" signature="rusEFI test.1.2.3"/>
<page number="0" size="32">
<constant name="limit">10000.0</constant>
<constant name="trim">-2.5</constant>
<constant name="mode">"auto"</constant>
<constant name="flag">"yes"</constant>
<constant cols="2" name="map" rows="2">
 1.0 2.0
 3.0 4.0
</constant>
<constant name="gain">0.3</constant>
<constant name="name">"Aprilia"</constant>
<constant name="other">7.0</constant>
</page>
</msq>
"#;

    fn file() -> TuneFile {
        TuneFile::from_text(TUNE, EcuDef::parse(INI, &[]).unwrap())
    }

    #[test]
    fn only_differences_are_written_and_a_second_pass_finds_none() {
        let f = file();
        let pages = pages(&f).unwrap();
        assert_eq!(pages, vec![Page { index: 0, id: [0, 0], size: 32 }]);
        let mut ecu = vec![vec![0u8; 32]];
        ecu[0][31] = 0xAB;
        ecu[0][3] = 0b1000_0000;
        let p = plan(&f, pages.clone(), ecu).unwrap();
        assert_eq!(p.changes.len(), 7);
        assert_eq!(&p.after[0][0..4], &[0x10, 0x27, (-5i8) as u8, 0b1000_0110]);
        assert_eq!(&p.after[0][4..8], &[10, 20, 30, 40]);
        assert_eq!(&p.after[0][8..12], &0.3f32.to_le_bytes());
        assert_eq!(&p.after[0][12..20], b"Aprilia\0");
        assert_eq!(p.after[0][31], 0xAB, "bytes no setting names are kept");
        let again = plan(&f, pages, p.after.clone()).unwrap();
        assert!(again.changes.is_empty() && again.after == again.before);
    }

    #[test]
    fn the_backup_holds_the_engine_computers_values() {
        let f = file();
        let p = plan(&f, pages(&f).unwrap(), vec![vec![0u8; 32]]).unwrap();
        let bytes = backup(&f, &p, "test", "today").unwrap();
        let back = msq::Msq::parse(&bytes).unwrap();
        let value = |n: &str| back.entries[back.index(n).unwrap()].value.clone();
        assert_eq!(value("limit"), Value::Numbers(vec![0.0]));
        assert_eq!(value("mode"), Value::Text("off".into()));
        assert_eq!(value("map"), Value::Numbers(vec![0.0; 4]));
        assert_eq!(value("other"), Value::Numbers(vec![7.0]), "unburnable pages keep the file's value");
    }

    #[test]
    fn a_value_that_cannot_be_stored_stops_everything() {
        for (was, now) in [("-2.5", "90.0"), ("\"auto\"", "\"sideways\""), ("Aprilia", "Far too long a name")] {
            let f = TuneFile::from_text(&TUNE.replace(was, now), EcuDef::parse(INI, &[]).unwrap());
            assert!(plan(&f, pages(&f).unwrap(), vec![vec![0u8; 32]]).is_err(), "{now}");
        }
    }

    /// `RUSEFI_INI=... RUSEFI_MSQ=... cargo test a_real_tune -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn a_real_tune_round_trips() {
        let path = |v: &str| std::path::PathBuf::from(std::env::var(v).unwrap());
        let f = TuneFile::open(&path("RUSEFI_MSQ"), Some(&path("RUSEFI_INI")), &[]).unwrap();
        let pages = pages(&f).unwrap();
        println!("pages: {pages:?}");
        let empty = pages.iter().map(|p| vec![0u8; p.size]).collect();
        let first = plan(&f, pages.clone(), empty).unwrap();
        println!("settings written over blank memory: {}", first.changes.len());
        let again = plan(&f, pages.clone(), first.after.clone()).unwrap();
        assert_eq!(again.changes, Vec::<String>::new());
        // Read back as a file and written again, nothing moves.
        let held = backup(&f, &again, "test", "today").unwrap();
        let tmp = std::env::temp_dir().join("flash-round-trip.msq");
        std::fs::write(&tmp, held).unwrap();
        let g = TuneFile::open(&tmp, Some(&path("RUSEFI_INI")), &[]).unwrap();
        let third = plan(&g, pages, first.after.clone()).unwrap();
        assert_eq!(third.changes, Vec::<String>::new());
        let _ = std::fs::remove_file(tmp);
    }
}
