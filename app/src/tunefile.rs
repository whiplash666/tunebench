//! An open `.msq` together with the definition that explains it. The rules for
//! limits, stored precision and unit conversion are in MECHANICS.md.

use crate::lang::{tr, trf};
use crate::ecudef::{self, Class, EcuDef, Num, Store};
use crate::msq::{self, Msq, Value};
use std::path::{Path, PathBuf};

/// Gasoline's stoichiometric ratio, used to convert AFR and lambda.
const STOICH: f64 = 14.7;

/// What is known about a numeric setting.
#[derive(Default, Clone)]
pub struct Meta {
    pub units: String,
    pub digits: usize,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// The smallest change the engine computer can store.
    pub step: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct TableRef {
    pub title: String,
    pub x: Option<String>,
    pub y: Option<String>,
    pub z: String,
    pub x_name: String,
    pub y_name: String,
}

#[derive(Clone, Debug)]
pub struct CurveRef {
    pub id: String,
    pub title: String,
    pub x: String,
    pub ys: Vec<String>,
    pub x_name: String,
    pub y_name: String,
}

pub struct TuneFile {
    pub msq: Msq,
    pub def: Option<EcuDef>,
    pub def_path: Option<PathBuf>,
    pub path: PathBuf,
    /// Anything the person should know about how this file loaded.
    pub notes: Vec<String>,
    tables: Vec<TableRef>,
    curves: Vec<CurveRef>,
}

fn degrees(u: &str) -> Option<char> {
    match u.trim().trim_start_matches(['°', 'º']) {
        "F" => Some('F'),
        "C" => Some('C'),
        _ => None,
    }
}

/// The conversion from the file's units to the definition's, if one applies.
fn conversion(file: &str, def: &str) -> Option<fn(f64) -> f64> {
    match (degrees(file), degrees(def)) {
        (Some('C'), Some('F')) => return Some(|v| v * 9.0 / 5.0 + 32.0),
        (Some('F'), Some('C')) => return Some(|v| (v - 32.0) * 5.0 / 9.0),
        _ => {}
    }
    if file.eq_ignore_ascii_case("AFR") && def.eq_ignore_ascii_case("Lambda") {
        Some(|v| v / STOICH)
    } else if file.eq_ignore_ascii_case("Lambda") && def.eq_ignore_ascii_case("AFR") {
        Some(|v| v * STOICH)
    } else {
        None
    }
}

/// Stretch or shrink a table, blending between the old cells. Sizes are
/// (rows, columns) and values run row by row.
fn rescaled(v: &[f64], from: (usize, usize), to: (usize, usize)) -> Vec<f64> {
    let place = |i: usize, new: usize, old: usize| {
        let at = if new > 1 { i as f64 / (new - 1) as f64 * (old - 1) as f64 } else { 0.0 };
        let low = (at as usize).min(old - 1);
        (low, (low + 1).min(old - 1), at - low as f64)
    };
    let mut out = Vec::with_capacity(to.0 * to.1);
    for r in 0..to.0 {
        let (r0, r1, fr) = place(r, to.0, from.0);
        for c in 0..to.1 {
            let (c0, c1, fc) = place(c, to.1, from.1);
            let at = |r: usize, c: usize| v[r * from.1 + c];
            out.push(
                at(r0, c0) * (1.0 - fc) * (1.0 - fr)
                    + at(r0, c1) * fc * (1.0 - fr)
                    + at(r1, c0) * (1.0 - fc) * fr
                    + at(r1, c1) * fc * fr,
            );
        }
    }
    out
}

/// Carry over the cells both sizes have; new ones are zero.
fn copied(v: &[f64], from: (usize, usize), to: (usize, usize)) -> Vec<f64> {
    let mut out = vec![0.0; to.0 * to.1];
    for r in 0..from.0.min(to.0) {
        for c in 0..from.1.min(to.1) {
            out[r * to.1 + c] = v[r * from.1 + c];
        }
    }
    out
}

/// Table axis names used when there is no definition file.
const AXES: [(&str, &str, &str); 15] = [
    ("veTable1", "frpm_table1", "fmap_table1"),
    ("veTable2", "frpm_table2", "fmap_table2"),
    ("veTable3", "frpm_table3", "fmap_table3"),
    ("advanceTable1", "srpm_table1", "smap_table1"),
    ("advanceTable2", "srpm_table2", "smap_table2"),
    ("afrTable1", "arpm_table1", "amap_table1"),
    ("afrTable2", "arpm_table2", "amap_table2"),
    ("veTable", "rpmBins", "fuelLoadBins"),
    ("veTable", "veRpmBins", "veLoadBins"),
    ("veTable2", "fuelRPM2Bins", "fuelLoad2Bins"),
    ("advTable1", "rpmBins2", "mapBins1"),
    ("afrTable", "rpmBinsAFR", "loadBinsAFR"),
    ("ignitionTable", "ignitionRpmBins", "ignitionLoadBins"),
    ("lambdaTable", "lambdaRpmBins", "lambdaLoadBins"),
    ("sparkTable", "rpmBinsspark", "mapBinsspark"),
];

/// Folders where a tuning program on this computer keeps definition files.
pub fn definition_folders() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from) else {
        return vec![];
    };
    let mut out = vec![];
    let mut roots = vec![home.clone(), home.join("Documents")];
    roots.extend(["/opt", "C:\\Program Files (x86)\\EFIAnalytics", "/Applications"].map(PathBuf::from));
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with("TunerStudio") {
                out.push(e.path().join("config").join("ecuDef"));
            }
        }
    }
    out.push(home.join(".efiAnalytics/TunerStudio/config/ecuDef"));
    out.retain(|d| d.is_dir());
    out.sort();
    out
}

fn inis_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")))
        .collect();
    out.sort();
    out
}

/// Look for the definition matching a tune: first in its own project, then in
/// `extra` folders.
pub fn find_definition(tune: &Path, signature: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    if signature.trim().is_empty() {
        return None;
    }
    let dir = match tune.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let mut candidates = vec![dir.join("projectCfg/mainController.ini"), dir.join("../projectCfg/mainController.ini")];
    candidates.extend(inis_in(&dir.join("projectCfg")));
    candidates.extend(inis_in(dir));
    for d in extra {
        candidates.extend(inis_in(d));
    }
    candidates.into_iter().find(|p| {
        ecudef::read_text(p).is_ok_and(|t| ecudef::signatures(&t).iter().any(|s| s.trim() == signature.trim()))
    })
}

impl TuneFile {
    pub fn open(path: &Path, definition: Option<&Path>, extra: &[PathBuf]) -> Result<TuneFile, String> {
        let msq = Msq::load(path)?;
        let mut t = TuneFile {
            msq,
            def: None,
            def_path: None,
            path: path.to_path_buf(),
            notes: vec![],
            tables: vec![],
            curves: vec![],
        };
        let found = match definition {
            Some(p) => Some(p.to_path_buf()),
            None => find_definition(path, &t.msq.signature, extra),
        };
        if let Some(p) = found {
            t.use_definition(&p)?;
        } else {
            t.index();
        }
        Ok(t)
    }

    /// A file and its definition held in memory.
    #[cfg(test)]
    pub fn from_text(text: &str, def: EcuDef) -> TuneFile {
        let msq = Msq::parse(text.as_bytes()).expect("test tune");
        let mut t = TuneFile {
            msq,
            def: Some(def),
            def_path: None,
            path: PathBuf::new(),
            notes: vec![],
            tables: vec![],
            curves: vec![],
        };
        t.check();
        t.index();
        t
    }

    pub fn use_definition(&mut self, path: &Path) -> Result<(), String> {
        let def = EcuDef::load(path, &self.msq.settings)?;
        self.def = Some(def);
        self.def_path = Some(path.to_path_buf());
        self.check();
        self.index();
        Ok(())
    }

    /// Work out which tables and curves the file holds. Sizes never change, so
    /// this is done once per definition.
    fn index(&mut self) {
        self.tables = self.find_tables();
        self.curves = self.find_curves();
    }

    pub fn tables(&self) -> &[TableRef] {
        &self.tables
    }

    pub fn curves(&self) -> &[CurveRef] {
        &self.curves
    }

    /// Compare the file with the definition, converting units where they differ.
    fn check(&mut self) {
        self.notes.clear();
        let Some(def) = &self.def else { return };
        let mut notes = vec![];
        if !def.signatures.iter().any(|s| s.trim() == self.msq.signature.trim()) {
            notes.push(trf(
                "Signatures do not match. This tune is for \"{}\" but the definition is for \"{}\". Check every value.",
                &[&self.msq.signature.trim(), &def.signatures.first().map_or("", |s| s.trim())],
            ));
        }
        let mut converted = vec![];
        for i in 0..self.msq.entries.len() {
            let name = self.msq.entries[i].name.clone();
            let Some(c) = self.def.as_ref().and_then(|d| d.constants.get(&name)) else { continue };
            let (class, count, options) = (c.class, c.cols * c.rows, c.options.clone());
            let (rows, cols, fixed_size) = (c.rows, c.cols, c.fixed_size);
            let meta = self.meta(&name);
            let e = &mut self.msq.entries[i];
            match &mut e.value {
                Value::Numbers(n) => {
                    if let Some(f) = e.units.as_deref().and_then(|u| conversion(u, &meta.units)) {
                        for v in n.iter_mut() {
                            *v = f(*v);
                        }
                        converted.push(name.clone());
                    }
                    let (from_rows, from_cols) = (e.rows, e.cols);
                    let shaped = from_rows * from_cols == n.len();
                    let differs = n.len() != count || (shaped && (from_rows, from_cols) != (rows, cols));
                    if class == Class::Array && differs && !name.starts_with("UNALLOCATED") {
                        if shaped && count > 0 {
                            *n = if fixed_size {
                                copied(n, (from_rows, from_cols), (rows, cols))
                            } else {
                                rescaled(n, (from_rows, from_cols), (rows, cols))
                            };
                            (e.rows, e.cols) = (rows, cols);
                            notes.push(trf(
                                "{}: size did not match, so the values were {} from {}×{} to {}×{}.",
                                &[&name, &tr(if fixed_size { "copied across" } else { "rescaled" }), &from_rows, &from_cols, &rows, &cols],
                            ));
                        } else {
                            notes.push(trf("{}: {} values in the file, {} expected. Kept as in the file.", &[&name, &n.len(), &count]));
                        }
                    }
                    let low = meta.lo.is_some_and(|lo| n.iter().any(|v| *v < lo - 1e-6));
                    let high = meta.hi.is_some_and(|hi| n.iter().any(|v| *v > hi + 1e-6));
                    if (low || high) && !name.starts_with("UNALLOCATED") && !name.starts_with("KPaTarg") {
                        notes.push(trf(
                            "{}: a value is {} the allowed {}. Kept as in the file.",
                            &[
                                &name,
                                &tr(if high { "above" } else { "below" }),
                                &msq::number(if high { meta.hi } else { meta.lo }.unwrap_or(0.0)),
                            ],
                        ));
                    }
                }
                Value::Text(t) => {
                    if class == Class::Bits && !options.is_empty() && !options.contains(t) && t.parse::<f64>().is_err() {
                        notes.push(trf("{}: \"{}\" is not a choice in this firmware.", &[&name, &t]));
                    }
                }
            }
        }
        if !converted.is_empty() {
            notes.push(trf(
                "Units differed, so these were converted and will be saved converted: {}.",
                &[&converted.join(", ")],
            ));
        }
        self.notes = notes;
    }

    /// A setting's value as expressions see it: the number, or a choice's position.
    pub fn value(&self, name: &str) -> Option<f64> {
        let e = &self.msq.entries[self.msq.index(name)?];
        match &e.value {
            Value::Numbers(n) if n.len() == 1 => Some(n[0]),
            Value::Numbers(_) => None,
            Value::Text(t) => {
                let c = self.def.as_ref().and_then(|d| d.constants.get(name));
                match c.and_then(|c| c.options.iter().position(|o| o == t).map(|i| i as f64 + c.bit_offset)) {
                    Some(v) => Some(v),
                    None => t.parse().ok(),
                }
            }
        }
    }

    pub fn eval(&self, expr: &str) -> Option<f64> {
        ecudef::eval(expr, &|n| self.value(n))
    }

    /// A menu or field condition; unknown ones count as true.
    pub fn holds(&self, condition: Option<&str>) -> bool {
        condition.and_then(|c| self.eval(c)).is_none_or(|v| v != 0.0)
    }

    fn resolve(&self, n: &Num) -> Option<f64> {
        match n {
            Num::None => None,
            Num::Lit(v) => Some(*v),
            Num::Expr(e) => self.eval(e),
        }
    }

    /// `"%"` or `{ bitStringValue(list, index) }`.
    pub fn units_text(&self, units: &str) -> Option<String> {
        if !units.starts_with('{') {
            return Some(units.to_string());
        }
        let inner = units.trim_start_matches('{').trim_end_matches('}').trim();
        let args = inner.strip_prefix("bitStringValue")?.trim().strip_prefix('(')?.strip_suffix(')')?;
        let (list, index) = args.split_once(',')?;
        let c = self.def.as_ref()?.constants.get(list.trim())?;
        c.options.get(self.eval(index.trim())? as usize).cloned()
    }

    /// A setting's scale and offset, as they stand with this file's choices.
    pub fn scale_of(&self, c: &ecudef::Constant) -> (f64, f64) {
        (self.resolve(&c.scale).unwrap_or(1.0), self.resolve(&c.translate).unwrap_or(0.0))
    }

    fn scaling(&self, name: &str) -> Option<(Store, f64, f64)> {
        let c = self.def.as_ref()?.constants.get(name)?;
        let scale = self.resolve(&c.scale).unwrap_or(1.0);
        let translate = self.resolve(&c.translate).unwrap_or(0.0);
        (scale != 0.0).then_some((c.store?, scale, translate))
    }

    pub fn meta(&self, name: &str) -> Meta {
        let entry = self.msq.index(name).map(|i| &self.msq.entries[i]);
        let c = self.def.as_ref().and_then(|d| d.constants.get(name));
        let file_units = entry.and_then(|e| e.units.clone()).unwrap_or_default();
        let file_digits = entry.and_then(|e| e.digits);
        let Some(c) = c else {
            let digits = file_digits.unwrap_or(2);
            return Meta { units: file_units, digits, ..Meta::default() };
        };
        let units = self.units_text(&c.units).unwrap_or(file_units);
        let digits = self.resolve(&c.digits).map(|d| d.clamp(0.0, 8.0) as usize).or(file_digits).unwrap_or(0);
        let (mut lo, mut hi) = (self.resolve(&c.lo), self.resolve(&c.hi));
        let mut step = None;
        if let Some((store, scale, translate)) = self.scaling(name) {
            if store != Store::F32 {
                step = Some(scale.abs());
                // Limits are pulled inwards to values that can be stored.
                lo = lo.map(|lo| (((lo / scale - translate) as f32 as f64).ceil() + translate) * scale);
                hi = hi.map(|hi| ((hi / scale) + 1e-9).floor() * scale);
            }
        }
        if let (Some(a), Some(b)) = (lo, hi) {
            if a > b {
                (lo, hi) = (None, None);
            }
        }
        Meta { units, digits, lo, hi, step }
    }

    /// The nearest value the engine computer can hold, within the limits.
    pub fn fit(&self, name: &str, mut v: f64) -> f64 {
        if !v.is_finite() {
            return 0.0;
        }
        let meta = self.meta(name);
        if let Some(hi) = meta.hi {
            v = v.min(hi);
        }
        if let Some(lo) = meta.lo {
            v = v.max(lo);
        }
        if let Some((store, scale, translate)) = self.scaling(name) {
            v = match store.range() {
                Some((a, b)) => {
                    let raw = (v / scale - translate + 0.5).floor().clamp(a, b);
                    (raw + translate) * scale
                }
                None => (f64::from((v / scale - translate) as f32) + translate) * scale,
            };
        }
        (v * 1e7).round() / 1e7
    }

    /// Change one number of a setting.
    pub fn set_number(&mut self, name: &str, at: usize, v: f64) {
        let v = self.fit(name, v);
        let Some(i) = self.msq.index(name) else { return };
        if let Value::Numbers(n) = &mut self.msq.entries[i].value {
            if let Some(slot) = n.get_mut(at) {
                *slot = v;
            }
        }
    }

    pub fn set_text(&mut self, name: &str, text: String) {
        let Some(i) = self.msq.index(name) else { return };
        let limit = self.def.as_ref().and_then(|d| d.constants.get(name)).filter(|c| c.class == Class::Text);
        let text = match limit {
            Some(c) if c.rows > 0 => text.chars().take(c.rows).collect(),
            _ => text,
        };
        if let Value::Text(t) = &mut self.msq.entries[i].value {
            *t = text;
        }
    }

    pub fn numbers(&self, name: &str) -> Option<&[f64]> {
        self.msq.entries[self.msq.index(name)?].numbers()
    }

    fn length(&self, name: &str) -> usize {
        self.numbers(name).map_or(0, <[f64]>::len)
    }

    fn find_tables(&self) -> Vec<TableRef> {
        let shape = |z: &str| {
            let e = &self.msq.entries[self.msq.index(z)?];
            (e.rows > 1 && e.cols > 1 && e.numbers()?.len() == e.rows * e.cols).then_some((e.cols, e.rows))
        };
        match &self.def {
            Some(d) => d
                .tables
                .iter()
                .filter_map(|t| {
                    let (nx, ny) = shape(&t.z)?;
                    let fits = |n: &str, len: usize| (self.length(n) == len).then(|| n.to_string());
                    Some(TableRef {
                        title: t.title.clone(),
                        x: fits(&t.x, nx),
                        y: fits(&t.y, ny),
                        z: t.z.clone(),
                        x_name: t.x_channel.clone(),
                        y_name: t.y_channel.clone(),
                    })
                })
                .collect(),
            None => self
                .msq
                .entries
                .iter()
                .filter_map(|e| {
                    let (nx, ny) = shape(&e.name)?;
                    let axis = AXES.iter().find(|a| a.0 == e.name && self.length(a.1) == nx && self.length(a.2) == ny);
                    Some(TableRef {
                        title: e.name.clone(),
                        x: axis.map(|a| a.1.to_string()),
                        y: axis.map(|a| a.2.to_string()),
                        z: e.name.clone(),
                        x_name: axis.map_or("column", |a| a.1).to_string(),
                        y_name: axis.map_or("row", |a| a.2).to_string(),
                    })
                })
                .collect(),
        }
    }

    fn find_curves(&self) -> Vec<CurveRef> {
        let Some(d) = &self.def else { return vec![] };
        d.curves
            .iter()
            .filter_map(|c| {
                let n = self.length(&c.x);
                let ys: Vec<String> = c.ys.iter().filter(|y| self.length(y) == n).cloned().collect();
                (n >= 2 && !ys.is_empty()).then(|| CurveRef {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    x: c.x.clone(),
                    ys,
                    x_name: c.x_label.clone(),
                    y_name: c.y_label.clone(),
                })
            })
            .collect()
    }

    /// The table shown by a menu entry, which names either its id or its map.
    pub fn table_for(&self, id: &str) -> Option<TableRef> {
        let z = &self.def.as_ref()?.tables.iter().find(|t| t.id == id || t.map_id == id)?.z;
        self.tables().iter().find(|t| &t.z == z).cloned()
    }

    /// True when the firmware's menus all hide this table under the current
    /// settings (for example the 12 × 12 twin of a 16 × 16 table).
    pub fn hidden(&self, z: &str) -> bool {
        let Some(d) = &self.def else { return false };
        let ids: Vec<&str> =
            d.tables.iter().filter(|t| t.z == z).flat_map(|t| [t.id.as_str(), t.map_id.as_str()]).collect();
        let mut listed = d.menus.iter().flat_map(|m| &m.items).filter(|i| ids.contains(&i.target.as_str())).peekable();
        listed.peek().is_some() && !listed.any(|i| self.holds(i.visible.as_deref()))
    }

    /// The main fuel, ignition and target tables, under the names firmwares use.
    pub fn main_table(&self, kind: usize) -> Option<TableRef> {
        const NAMES: [&[&str]; 3] = [
            &["veTable1", "veTable1dozen", "veTable", "veBins1", "veBins"],
            &["advanceTable1", "advTable1", "ignitionTable", "sparkTable", "advanceTable"],
            &["afrTable1", "afrTable", "lambdaTable", "afrBins1"],
        ];
        let tables = self.tables();
        NAMES[kind].iter().find_map(|n| tables.iter().find(|t| t.z == *n && !self.hidden(n))).cloned()
    }

    pub fn dirty(&self) -> bool {
        self.msq.dirty()
    }

    pub fn save(&mut self, path: &Path, seconds_since_1970: u64) -> Result<(), String> {
        let author = concat!("TuneBench ", env!("CARGO_PKG_VERSION"));
        self.msq.save(path, author, &msq::date_text(seconds_since_1970))?;
        self.path = path.to_path_buf();
        Ok(())
    }

    pub fn name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> TuneFile {
        let mut t = TuneFile {
            msq: Msq::parse(msq::SAMPLE.as_bytes()).unwrap(),
            def: Some(EcuDef::parse(ecudef::SAMPLE, &["CELSIUS".into()]).unwrap()),
            def_path: None,
            path: PathBuf::new(),
            notes: vec![],
            tables: vec![],
            curves: vec![],
        };
        t.check();
        t.index();
        t
    }

    #[test]
    fn stores_only_what_the_engine_computer_can_hold() {
        let mut t = demo();
        t.set_number("reqFuel", 0, 12.3456);
        assert_eq!(t.value("reqFuel"), Some(12.3));
        t.set_number("reqFuel", 0, 99.0);
        assert_eq!(t.value("reqFuel"), Some(25.5));
        t.set_number("veTable1", 1, 300.0);
        assert_eq!(t.numbers("veTable1").unwrap()[1], 255.0);
        assert_eq!(t.value("cyl"), Some(2.0));
    }

    #[test]
    fn finds_tables_and_their_axes() {
        let t = demo();
        let ve = t.main_table(0).unwrap();
        assert_eq!((ve.x.as_deref(), ve.y.as_deref()), (Some("frpm_table1"), Some("fmap_table1")));
        assert_eq!(t.table_for("ve1Map").unwrap().z, "veTable1");
        assert_eq!(t.meta("fmap_table1").units, "3");
        assert!(t.holds(Some("reqFuel > 1")) && !t.holds(Some("reqFuel > 100")));
    }

    #[test]
    fn a_table_of_another_size_is_rescaled_or_copied() {
        let old = [10.0, 20.0, 30.0, 40.0];
        assert_eq!(rescaled(&old, (2, 2), (3, 3)), [10., 15., 20., 20., 25., 30., 30., 35., 40.]);
        assert_eq!(rescaled(&[10.0, 30.0], (2, 1), (3, 1)), [10., 20., 30.]);
        assert_eq!(copied(&old, (2, 2), (3, 3)), [10., 20., 0., 30., 40., 0., 0., 0., 0.]);
    }

    #[test]
    fn a_rescaled_table_is_saved_with_its_new_size() {
        let text = msq::SAMPLE.replace("cols=\"3\" digits=\"0\" name=\"veTable1\" rows=\"2\"", "cols=\"2\" digits=\"0\" name=\"veTable1\" rows=\"3\"");
        let mut t = demo();
        t.msq = Msq::parse(text.as_bytes()).unwrap();
        t.check();
        assert!(t.notes.iter().any(|n| n.contains("rescaled")), "{:?}", t.notes);
        let saved = Msq::parse(&t.msq.to_bytes("me", "now")).unwrap();
        let ve = &saved.entries[saved.index("veTable1").unwrap()];
        assert_eq!((ve.rows, ve.cols), (2, 3));
        assert_eq!(ve.numbers().unwrap().len(), 6);
        t.msq.revert();
        assert!(!t.msq.dirty());
    }

    #[test]
    fn converts_temperature_units() {
        assert_eq!(conversion("°C", "F").map(|f| f(100.0)), Some(212.0));
        assert_eq!(conversion("F", "C").map(|f| f(32.0)), Some(0.0));
        assert_eq!(conversion("AFR", "Lambda").map(|f| f(14.7)), Some(1.0));
        assert!(conversion("kPa", "kPa").is_none());
    }
}

/// Checks against real files on this computer; they are skipped unless
/// `TUNEBENCH_CORPUS` names a folder of tuning projects and
/// `TUNEBENCH_DEFS` a folder of definition files.
#[cfg(test)]
mod corpus {
    use super::*;

    fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, ext, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                out.push(p);
            }
        }
    }

    #[test]
    fn every_tune_loads_saves_and_reads_back() {
        let Some(dir) = std::env::var_os("TUNEBENCH_CORPUS") else { return };
        let mut files = vec![];
        walk(Path::new(&dir), "msq", &mut files);
        files.sort();
        let extra = definition_folders();
        for p in &files {
            let bytes = std::fs::read(p).unwrap();
            let mut t = match TuneFile::open(p, None, &extra) {
                Ok(t) => t,
                // One example restore point is an empty shell.
                Err(e) if e.contains("holds no settings") => continue,
                Err(e) => panic!("{}: {e}", p.display()),
            };
            if t.def.is_none() {
                println!("no definition for {} ({:?})", t.name(), t.msq.signature);
                assert!(!p.ends_with("CurrentTune.msq"));
            }
            if !t.dirty() {
                assert!(t.msq.to_bytes("a", "b") == bytes, "{}: untouched file changed", p.display());
            }
            if p.ends_with("CurrentTune.msq") {
                println!(
                    "{}: {} settings, {} tables, {} curves, main {:?}, def {:?}",
                    t.name(),
                    t.msq.entries.len(),
                    t.tables().len(),
                    t.curves().len(),
                    [0, 1, 2].map(|k| t.main_table(k).map(|m| (m.z, m.x, m.y))),
                    t.def_path.as_ref().map(|d| d.display().to_string()),
                );
                for n in t.notes.iter().take(12) {
                    println!("   note: {n}");
                }
                println!("   notes: {}", t.notes.len());
                // Storing every value back unchanged must not move any of them.
                let mut moved = vec![];
                let entries: Vec<_> = t.msq.entries.iter().map(|e| (e.name.clone(), e.value.clone())).collect();
                for (name, value) in &entries {
                    if let msq::Value::Numbers(n) = value {
                        let meta = t.meta(name);
                        for (i, v) in n.iter().enumerate() {
                            let inside = meta.lo.is_none_or(|l| *v >= l) && meta.hi.is_none_or(|h| *v <= h);
                            let fitted = t.fit(name, *v);
                            let tol = meta.step.unwrap_or(1e-6) * 0.51 + 1e-6;
                            if inside && (fitted - v).abs() > tol {
                                moved.push(format!("{name}[{i}] {v} -> {fitted}"));
                            }
                        }
                    }
                }
                assert!(moved.is_empty(), "{}: {} values move, e.g. {:?}", t.name(), moved.len(), &moved[..moved.len().min(8)]);
                // Edit a table cell, save to a copy and read it back.
                let z = t.main_table(0).unwrap().z;
                let old = t.numbers(&z).unwrap()[0];
                t.set_number(&z, 0, old + 1.0);
                let copy = std::env::temp_dir().join("tunebench-corpus.msq");
                std::fs::write(&copy, &bytes).unwrap();
                t.save(&copy, 0).unwrap();
                let back = TuneFile::open(&copy, t.def_path.as_deref(), &[]).unwrap();
                assert_eq!(back.numbers(&z).unwrap()[0], old + 1.0);
                let saved = std::fs::read(&copy).unwrap();
                let differing = bytes.split(|&b| b == b'\n').zip(saved.split(|&b| b == b'\n')).filter(|(a, b)| a != b).count();
                println!("   lines differing after one edit: {differing}");
            }
        }
        println!("{} tune files checked", files.len());
    }

    #[test]
    fn every_definition_parses() {
        let Some(dir) = std::env::var_os("TUNEBENCH_DEFS") else { return };
        let mut files = vec![];
        walk(Path::new(&dir), "ini", &mut files);
        let (mut ok, mut bad) = (0, vec![]);
        for p in &files {
            let text = ecudef::read_text(p).unwrap();
            match EcuDef::parse(&text, &[]) {
                Ok(d) if !d.signatures.is_empty() && !d.tables.is_empty() => ok += 1,
                Ok(d) => bad.push(format!(
                    "{}: {} signatures, {} tables, {} settings",
                    p.display(),
                    d.signatures.len(),
                    d.tables.len(),
                    d.constants.len()
                )),
                Err(e) => bad.push(format!("{}: {e}", p.display())),
            }
        }
        println!("{ok} definitions parsed; others: {bad:#?}");
    }
}

/// A tune made up from a definition alone, to try every screen's lookups on
/// firmwares without an example tune. `TUNEBENCH_INI` names the definition.
#[cfg(test)]
mod from_definition {
    use super::*;

    #[test]
    fn a_tune_for_this_definition_opens_with_its_tables() {
        let Some(ini) = std::env::var_os("TUNEBENCH_INI") else { return };
        let def = EcuDef::load(Path::new(&ini), &[]).unwrap();
        let mut xml = format!(
            "<msq><versionInfo signature=\"{}\"/><page>\n",
            def.signatures[0].replace('&', "&amp;")
        );
        for name in &def.order {
            let c = &def.constants[name];
            let value = match c.class {
                Class::Bits => format!("\"{}\"", c.options.first().map_or("", |s| s)),
                Class::Text => "\"\"".into(),
                _ => (0..c.cols * c.rows).map(|i| format!("{} ", i % 100)).collect(),
            };
            let value = value.replace('&', "&amp;").replace('<', "&lt;");
            xml += &format!("<constant name=\"{name}\" rows=\"{}\" cols=\"{}\">{value}</constant>\n", c.rows, c.cols);
        }
        xml += "</page></msq>";
        let path = std::env::temp_dir().join("tunebench-made-up.msq");
        std::fs::write(&path, xml).unwrap();
        let t = TuneFile::open(&path, Some(Path::new(&ini)), &[]).unwrap();
        println!(
            "{} settings, {} tables, {} curves, {} menus, {} dialogs; main {:?}",
            t.msq.entries.len(),
            t.tables().len(),
            t.curves().len(),
            def.menus.len(),
            def.dialogs.len(),
            [0, 1, 2].map(|k| t.main_table(k).map(|m| (m.z, m.x, m.y))),
        );
        assert!(t.main_table(0).is_some());
    }
}
