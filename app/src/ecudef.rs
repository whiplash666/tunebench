//! The firmware's definition file (`.ini`): what each setting in a tune means,
//! its limits, and how the tables and menus are arranged. It is read from the
//! person's own computer; none of it is built into the app.

use crate::lang::{tr, trf};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A number in a definition: written out, or worked out from other settings.
#[derive(Clone, Debug, PartialEq)]
pub enum Num {
    None,
    Lit(f64),
    Expr(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Class {
    Scalar,
    Array,
    Bits,
    Text,
}

/// How a value is stored on the engine computer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Store {
    U08,
    S08,
    U16,
    S16,
    U32,
    S32,
    F32,
}

impl Store {
    fn parse(s: &str) -> Option<Store> {
        Some(match s {
            "U08" => Store::U08,
            "S08" => Store::S08,
            "U16" => Store::U16,
            "S16" => Store::S16,
            "U32" => Store::U32,
            "S32" => Store::S32,
            "F32" => Store::F32,
            _ => return None,
        })
    }
    /// The smallest and largest whole number it holds.
    pub fn range(self) -> Option<(f64, f64)> {
        match self {
            Store::U08 => Some((0.0, 255.0)),
            Store::S08 => Some((-128.0, 127.0)),
            Store::U16 => Some((0.0, 65_535.0)),
            Store::S16 => Some((-32_768.0, 32_767.0)),
            Store::U32 => Some((0.0, 4_294_967_295.0)),
            Store::S32 => Some((-2_147_483_648.0, 2_147_483_647.0)),
            Store::F32 => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Constant {
    pub class: Class,
    pub store: Option<Store>,
    pub cols: usize,
    pub rows: usize,
    /// Text, or an expression in braces.
    pub units: String,
    pub scale: Num,
    pub translate: Num,
    pub lo: Num,
    pub hi: Num,
    pub digits: Num,
    /// Added to a choice's position to give its value in expressions.
    pub bit_offset: f64,
    pub options: Vec<String>,
    /// `noSizeMutation`: a tune of another size is copied across, not rescaled.
    pub fixed_size: bool,
    /// Where it lives on the engine computer: page (from one) and byte.
    pub page: usize,
    pub offset: Option<usize>,
    /// For on/off and small coded values: first and last bit.
    pub bits: (u32, u32),
    /// False for a second name of bytes another setting already saves.
    pub saved: bool,
}

/// One page of the engine computer's memory.
#[derive(Clone, Debug, Default)]
pub struct PageDef {
    pub id: [u8; 2],
    pub size: usize,
    /// Has a burn command of its own.
    pub burn: bool,
}

#[derive(Debug, Default)]
pub struct TableDef {
    pub id: String,
    pub map_id: String,
    pub title: String,
    pub x: String,
    pub x_channel: String,
    pub y: String,
    pub y_channel: String,
    pub z: String,
}

#[derive(Debug, Default)]
pub struct CurveDef {
    pub id: String,
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub x: String,
    pub ys: Vec<String>,
}

#[derive(Debug)]
pub struct MenuItem {
    /// Empty for a separator or a group heading.
    pub target: String,
    pub label: String,
    pub depth: u8,
    pub enable: Option<String>,
    pub visible: Option<String>,
}

#[derive(Debug)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

#[derive(Debug)]
pub enum Part {
    Field { label: String, name: Option<String>, enable: Option<String>, visible: Option<String> },
    Panel { id: String, enable: Option<String>, visible: Option<String> },
    /// A button that would tell the engine computer to do something.
    Button { label: String, command: String, visible: Option<String> },
}

#[derive(Debug, Default)]
pub struct DialogDef {
    pub title: String,
    pub parts: Vec<Part>,
}

/// One `filter =` row of the auto-tune section. A reading is left out when
/// `channel op value` is true. The `std_` filters have a name only.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub name: String,
    pub label: String,
    pub channel: String,
    pub op: String,
    pub value: f64,
}

/// The first `veAnalyzeMap` of the `[VeAnalyze]` section: which tables
/// auto-tune works with.
#[derive(Debug, Default)]
pub struct Analyze {
    /// Table ids, as in `[TableEditor]`.
    pub table: String,
    pub target: String,
    pub filters: Vec<Filter>,
    /// A second map appeared, so later filters are not this one's.
    closed: bool,
}

/// Split the way these rows are written: on commas, spaces and tabs, but not
/// inside quotes or braces. A `;` starts a comment.
fn words(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut quoted, mut depth) = (false, 0i32);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '{' if !quoted => depth += 1,
            '}' if !quoted => depth -= 1,
            ',' | ' ' | '\t' if !quoted && depth <= 0 => {
                out.push(String::new());
                continue;
            }
            ';' if !quoted && depth <= 0 => break,
            _ => {}
        }
        if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// One row of `[GaugeConfigurations]`.
#[derive(Debug)]
pub struct GaugeDef {
    /// The live value it shows.
    pub channel: String,
    pub title: String,
    /// Text, or an expression in braces.
    pub units: String,
    /// Lowest, highest, low danger, low warning, high warning, high danger.
    pub limits: [Num; 6],
    pub digits: Num,
}

/// One `indicator =` light of `[FrontPage]`.
#[derive(Debug)]
pub struct Indicator {
    /// Lit while this is not zero.
    pub expr: String,
    pub off: String,
    pub on: String,
    /// Background and text colour names: off, then on.
    pub colours: [String; 4],
}

#[derive(Debug, Default)]
pub struct EcuDef {
    /// `[ControllerCommands]`: what the buttons send.
    pub commands: HashMap<String, Vec<u8>>,
    pub pages: Vec<PageDef>,
    /// The page the following constants are on, while reading.
    page: usize,
    pub gauges: HashMap<String, GaugeDef>,
    /// The names of the gauges the first screen shows, left to right, top to bottom.
    pub front_gauges: [String; 8],
    pub indicators: Vec<Indicator>,
    pub analyze: Option<Analyze>,
    pub signatures: Vec<String>,
    pub constants: HashMap<String, Constant>,
    pub order: Vec<String>,
    pub tables: Vec<TableDef>,
    pub curves: Vec<CurveDef>,
    pub menus: Vec<Menu>,
    pub dialogs: HashMap<String, DialogDef>,
    pub help: HashMap<String, String>,
}

/// Split at commas outside quotes, braces and brackets; `;` starts a comment.
fn split(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut quoted, mut depth) = (false, 0i32);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '{' | '(' | '[' if !quoted => depth += 1,
            '}' | ')' | ']' if !quoted => depth -= 1,
            ',' if !quoted && depth <= 0 => {
                out.push(String::new());
                continue;
            }
            ';' if !quoted && depth <= 0 => break,
            _ => {}
        }
        if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out.iter().map(|s| s.trim().to_string()).collect()
}

pub fn unquote(s: &str) -> String {
    s.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(s).to_string()
}

fn braced(s: &str) -> Option<String> {
    s.strip_prefix('{').and_then(|t| t.strip_suffix('}')).map(|t| t.trim().to_string())
}

fn num(s: Option<&String>) -> Num {
    match s {
        None => Num::None,
        Some(s) if s.is_empty() => Num::None,
        Some(s) => match braced(s) {
            Some(e) => Num::Expr(e),
            None => s.parse().map_or_else(|_| Num::Expr(s.clone()), Num::Lit),
        },
    }
}

pub fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| trf("Could not open {}: {}", &[&path.display(), &e]))?;
    Ok(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    })
}

/// Every signature a definition names, without reading the whole of it.
pub fn signatures(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once('=')?;
            (k.trim() == "signature").then(|| unquote(&split(v)[0]))
        })
        .collect()
}

/// `#if` handling.
struct Conditions {
    set: HashSet<String>,
    /// Chosen by the project the tune came from; the file cannot override these.
    forced: HashMap<String, bool>,
    /// (enclosing block active, a branch has been taken, this branch active)
    stack: Vec<(bool, bool, bool)>,
}

impl Conditions {
    fn active(&self) -> bool {
        self.stack.last().is_none_or(|s| s.2)
    }
    fn on(&self, name: &str) -> bool {
        self.forced.get(name).copied().unwrap_or_else(|| self.set.contains(name))
    }
    /// Returns true when the line was a directive.
    fn directive(&mut self, line: &str, defines: &mut HashMap<String, Vec<String>>) -> bool {
        let line = line.split(';').next().unwrap_or("").trim_end();
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match word {
            "#if" => {
                let outer = self.active();
                let yes = outer && self.on(rest);
                self.stack.push((outer, yes, yes));
            }
            "#elif" => {
                let on = self.on(rest);
                if let Some(s) = self.stack.last_mut() {
                    s.2 = s.0 && !s.1 && on;
                    s.1 |= s.2;
                }
            }
            "#else" => {
                if let Some(s) = self.stack.last_mut() {
                    s.2 = s.0 && !s.1;
                    s.1 |= s.2;
                }
            }
            "#endif" => {
                self.stack.pop();
            }
            "#set" if self.active() => {
                self.set.insert(rest.to_string());
            }
            "#unset" if self.active() => {
                self.set.remove(rest);
            }
            "#define" => return false,
            _ => {}
        }
        let _ = defines;
        true
    }
}

/// Work out which options the tune's project settings switch on and off.
fn forced_settings(text: &str, settings: &[String]) -> HashMap<String, bool> {
    let mut forced = HashMap::new();
    let mut groups: Vec<Vec<String>> = vec![];
    for line in text.lines().map(str::trim) {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "settingGroup" => groups.push(vec![]),
            "settingOption" => {
                if let Some(g) = groups.last_mut() {
                    g.push(split(v)[0].clone());
                }
            }
            _ => {}
        }
    }
    for g in &groups {
        if let Some(chosen) = g.iter().find(|o| settings.contains(o)) {
            for o in g {
                forced.insert(o.clone(), o == chosen);
            }
        }
    }
    for s in settings {
        forced.insert(s.clone(), true);
    }
    forced
}

impl EcuDef {
    fn analyze_row(&mut self, key: &str, words: &[String]) {
        let word = |i: usize| words.get(i).map(|s| unquote(s)).unwrap_or_default();
        match (key, &mut self.analyze) {
            ("veAnalyzeMap", None) => {
                self.analyze = Some(Analyze { table: word(0), target: word(1), ..Analyze::default() });
            }
            ("veAnalyzeMap", Some(a)) => a.closed = true,
            ("filter", Some(a)) if !a.closed => {
                let name = word(0);
                if name.starts_with("std_") {
                    a.filters.push(Filter { label: name.clone(), name, channel: String::new(), op: String::new(), value: 0.0 });
                } else if let Ok(value) = word(4).parse() {
                    a.filters.push(Filter { name, label: word(1), channel: word(2), op: word(3), value });
                }
            }
            _ => {}
        }
    }

    pub fn parse(text: &str, settings: &[String]) -> Result<EcuDef, String> {
        let mut def = EcuDef::default();
        let mut cond = Conditions { set: HashSet::new(), forced: forced_settings(text, settings), stack: vec![] };
        let mut defines: HashMap<String, Vec<String>> = HashMap::new();
        let mut section = String::new();
        let mut dialog = String::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if line.starts_with('#') {
                if !cond.directive(line, &mut defines) && cond.active() {
                    if let Some((name, value)) = line["#define".len()..].split_once('=') {
                        defines.insert(name.trim().to_string(), split(value));
                    }
                }
                continue;
            }
            if !cond.active() {
                continue;
            }
            if line.starts_with('[') {
                section = line[1..].split(']').next().unwrap_or("").to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, parts) = (key.trim(), split(value));
            let text_at = |i: usize| parts.get(i).map(|s| unquote(s)).unwrap_or_default();
            let brace_at = |from: usize, n: usize| parts.iter().skip(from).filter_map(|p| braced(p)).nth(n);
            if key == "signature" {
                def.signatures.push(text_at(0));
                continue;
            }
            match section.as_str() {
                // Only single, fixed messages: nothing with `$` variables.
                "ControllerCommands" if parts.len() == 1 && !value.contains('$') => {
                    if let Some(bytes) = message(&text_at(0)) {
                        def.commands.insert(key.to_string(), bytes);
                    }
                }
                "VeAnalyze" => def.analyze_row(key, &words(value)),
                "GaugeConfigurations" if parts.len() >= 5 => {
                    let gauge = GaugeDef {
                        channel: text_at(0),
                        title: text_at(1),
                        units: text_at(2),
                        limits: std::array::from_fn(|i| num(parts.get(3 + i))),
                        digits: num(parts.get(9)),
                    };
                    def.gauges.insert(key.to_string(), gauge);
                }
                "FrontPage" if key == "indicator" => {
                    if let Some(expr) = parts.first().and_then(|p| braced(p)) {
                        let (off, on) = (text_at(1), text_at(2));
                        let colours = std::array::from_fn(|i| text_at(3 + i));
                        def.indicators.push(Indicator { expr, off, on, colours });
                    }
                }
                "FrontPage" => {
                    let slot = key.strip_prefix("gauge").and_then(|n| n.parse::<usize>().ok());
                    if let Some(g) = slot.and_then(|n| def.front_gauges.get_mut(n.wrapping_sub(1))) {
                        *g = text_at(0);
                    }
                }
                "Constants" if key == "page" => def.page = text_at(0).parse().unwrap_or(0),
                "Constants" if matches!(key, "pageIdentifier" | "pageSize" | "burnCommand") => {
                    if def.pages.len() < parts.len() {
                        def.pages.resize_with(parts.len(), PageDef::default);
                    }
                    for (page, part) in def.pages.iter_mut().zip(&parts) {
                        let text = unquote(part);
                        match key {
                            "pageSize" => page.size = text.parse().unwrap_or(0),
                            "burnCommand" => page.burn = text == "B%2i",
                            _ => page.id = page_id(&text).unwrap_or_default(),
                        }
                    }
                }
                "Constants" => def.constant(key, &parts, &defines, false),
                "PcVariables" => def.constant(key, &parts, &defines, true),
                "TableEditor" => match key {
                    "table" => def.tables.push(TableDef {
                        id: text_at(0),
                        map_id: text_at(1),
                        title: text_at(2),
                        ..TableDef::default()
                    }),
                    _ => {
                        if let Some(t) = def.tables.last_mut() {
                            match key {
                                "xBins" => (t.x, t.x_channel) = (text_at(0), text_at(1)),
                                "yBins" => (t.y, t.y_channel) = (text_at(0), text_at(1)),
                                "zBins" => t.z = text_at(0),
                                _ => {}
                            }
                        }
                    }
                },
                "CurveEditor" => match key {
                    "curve" => def.curves.push(CurveDef { id: text_at(0), title: text_at(1), ..CurveDef::default() }),
                    _ => {
                        if let Some(c) = def.curves.last_mut() {
                            match key {
                                "columnLabel" => (c.x_label, c.y_label) = (text_at(0), text_at(1)),
                                "xBins" => c.x = text_at(0),
                                "yBins" => c.ys.push(text_at(0)),
                                _ => {}
                            }
                        }
                    }
                },
                "Menu" => match key {
                    "menu" => def.menus.push(Menu { title: text_at(0).replace('&', ""), items: vec![] }),
                    "subMenu" | "groupMenu" | "groupChildMenu" => {
                        let Some(menu) = def.menus.last_mut() else { continue };
                        let id = text_at(0);
                        let separator = id == "std_separator";
                        let label = parts.get(1).filter(|p| p.starts_with('"')).map(|p| unquote(p).replace('&', ""));
                        menu.items.push(MenuItem {
                            target: if separator || key == "groupMenu" { String::new() } else { id.clone() },
                            label: label.unwrap_or_default(),
                            depth: u8::from(key == "groupChildMenu"),
                            enable: brace_at(1, 0),
                            visible: brace_at(1, 1),
                        });
                    }
                    _ => {}
                },
                "UserDefined" => {
                    if key == "dialog" {
                        dialog = text_at(0);
                        def.dialogs.insert(dialog.clone(), DialogDef { title: text_at(1), parts: vec![] });
                        continue;
                    }
                    let Some(d) = def.dialogs.get_mut(&dialog) else { continue };
                    match key {
                        "field" | "slider" => {
                            let name = parts.get(1).filter(|p| !p.is_empty() && !p.starts_with('{')).map(|p| unquote(p));
                            d.parts.push(Part::Field {
                                label: text_at(0),
                                name,
                                enable: brace_at(1, 0),
                                visible: brace_at(1, 1),
                            });
                        }
                        "commandButton" => d.parts.push(Part::Button { label: text_at(0), command: text_at(1), visible: brace_at(2, 1) }),
                        "panel" => d.parts.push(Part::Panel {
                            id: text_at(0),
                            enable: brace_at(1, 0),
                            visible: brace_at(1, 1),
                        }),
                        _ => {}
                    }
                }
                "SettingContextHelp" => {
                    def.help.insert(key.to_string(), text_at(0).replace("\\n", "\n"));
                }
                _ => {}
            }
        }
        if def.constants.is_empty() {
            return Err(tr("This is not an ECU definition file: it lists no settings.").into());
        }
        Ok(def)
    }

    fn constant(&mut self, name: &str, parts: &[String], defines: &HashMap<String, Vec<String>>, pc: bool) {
        let class = match parts.first().map(String::as_str) {
            Some("scalar") => Class::Scalar,
            Some("array") => Class::Array,
            Some("bits") => Class::Bits,
            Some("string") => Class::Text,
            _ => return,
        };
        let mut c = Constant {
            class,
            store: parts.get(1).and_then(|s| Store::parse(s)),
            cols: 1,
            rows: 1,
            units: String::new(),
            scale: Num::None,
            translate: Num::None,
            lo: Num::None,
            hi: Num::None,
            digits: Num::None,
            bit_offset: 0.0,
            options: vec![],
            fixed_size: parts.iter().any(|p| p == "noSizeMutation"),
            page: self.page,
            offset: parts.get(2).filter(|_| !pc).and_then(|p| p.split('[').next()?.trim().parse().ok()),
            bits: (0, 0),
            saved: !parts.iter().any(|p| p == "noMsqSave"),
        };
        // Program-side variables have no memory offset.
        let mut i = if pc { 2 } else { 3 };
        match class {
            Class::Scalar | Class::Array => {
                if class == Class::Array {
                    let shape = parts.get(i).map(|s| s.trim_matches(['[', ']'])).unwrap_or("");
                    let mut dims = shape.split('x').filter_map(|d| d.trim().parse::<usize>().ok());
                    let first = dims.next().unwrap_or(1);
                    // `[16x12]` is 16 across and 12 down; `[16]` is a column.
                    match dims.next() {
                        Some(second) => (c.cols, c.rows) = (first, second),
                        None => c.rows = first,
                    }
                    i += 1;
                }
                c.units = parts.get(i).map(|s| if s.starts_with('{') { s.clone() } else { unquote(s) }).unwrap_or_default();
                c.scale = num(parts.get(i + 1));
                c.translate = num(parts.get(i + 2));
                c.lo = num(parts.get(i + 3));
                c.hi = num(parts.get(i + 4));
                c.digits = num(parts.get(i + 5));
            }
            Class::Bits => {
                // Older files write `188[0:0]`, without a comma before the bits.
                if let Some(joined) = parts.get(i - 1).filter(|p| p.contains('[') && !p.starts_with('[')) {
                    let spec = joined.split_once('[').map_or("", |s| s.1);
                    i -= 1;
                    c.bit_offset = bit_offset(spec);
                } else {
                    c.bit_offset = bit_offset(parts.get(i).map_or("", String::as_str));
                }
                if let Some(spec) = parts.get(i).and_then(|p| p.split_once('[')).map(|p| p.1.trim_end_matches(']')) {
                    if let Some((lo, hi)) = spec.split_once(':') {
                        let hi = hi.split(['+', '-']).next().unwrap_or("");
                        match (lo.trim().parse::<u32>(), hi.trim().parse::<u32>()) {
                            (Ok(lo), Ok(hi)) if lo <= hi && hi < 32 => c.bits = (lo, hi),
                            _ => c.offset = None,
                        }
                    }
                }
                options(&parts[(i + 1).min(parts.len())..], defines, &mut c.options, 0);
            }
            Class::Text => c.rows = parts.get(i).and_then(|s| s.parse().ok()).unwrap_or(0),
        }
        if !self.constants.contains_key(name) {
            self.order.push(name.to_string());
        }
        self.constants.insert(name.to_string(), c);
    }

    pub fn load(path: &Path, settings: &[String]) -> Result<EcuDef, String> {
        EcuDef::parse(&read_text(path)?, settings)
    }
}

/// The `+1` of `[4:7+1]`.
/// A quoted message with `\xNN` escapes.
pub fn message(text: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(u8::try_from(u32::from(c)).ok()?);
        } else if chars.next() == Some('x') {
            let hex: String = chars.by_ref().take(2).collect();
            out.push(u8::from_str_radix(&hex, 16).ok()?);
        } else {
            return None;
        }
    }
    Some(out)
}

/// `\x00\x01` as two bytes.
fn page_id(text: &str) -> Option<[u8; 2]> {
    let mut bytes = text.split("\\x").skip(1).map(|h| u8::from_str_radix(h, 16).ok());
    Some([bytes.next()??, bytes.next()??])
}

fn bit_offset(spec: &str) -> f64 {
    let spec = spec.trim_matches(['[', ']']);
    let Some((_, hi)) = spec.split_once(':') else { return 0.0 };
    hi.find(['+', '-']).map_or(0.0, |at| hi[at..].trim().trim_start_matches('+').parse().unwrap_or(0.0))
}

/// Choices may be written out, numbered (`3="Label"`) or taken from a `$list`.
fn options(parts: &[String], defines: &HashMap<String, Vec<String>>, out: &mut Vec<String>, depth: u8) {
    for p in parts {
        if let Some(list) = p.strip_prefix('$').and_then(|n| defines.get(n)) {
            if depth < 6 {
                options(list, defines, out, depth + 1);
            }
            continue;
        }
        if let Some((at, label)) = p.split_once('=') {
            if let Ok(at) = at.trim().parse::<usize>() {
                if at < 4096 {
                    if out.len() <= at {
                        out.resize(at + 1, "INVALID".into());
                    }
                    out[at] = unquote(label.trim());
                    continue;
                }
            }
        }
        if !p.is_empty() {
            out.push(unquote(p));
        }
    }
}

/// Work out an expression such as `algorithm == 6 || dualTable`. `None` when it
/// uses something a tune file does not hold.
pub fn eval(expr: &str, value: &dyn Fn(&str) -> Option<f64>) -> Option<f64> {
    let mut p = Expr { s: expr.as_bytes(), at: 0, value, depth: 0 };
    let v = p.choice()?;
    p.space();
    (p.at == p.s.len()).then_some(v).flatten()
}

struct Expr<'a> {
    s: &'a [u8],
    at: usize,
    value: &'a dyn Fn(&str) -> Option<f64>,
    depth: u32,
}

/// Operators by how tightly they bind, loosest first.
const LEVELS: [&[&str]; 10] = [
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!=", "="],
    &["<=", ">=", "<", ">"],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

impl Expr<'_> {
    fn space(&mut self) {
        while self.at < self.s.len() && self.s[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }
    fn eat(&mut self, op: &str) -> bool {
        self.space();
        if !self.s[self.at..].starts_with(op.as_bytes()) {
            return false;
        }
        // `|` must not take half of `||`, nor `&` half of `&&`.
        if (op == "|" || op == "&") && self.s.get(self.at + 1) == self.s.get(self.at) {
            return false;
        }
        self.at += op.len();
        true
    }
    /// `a ? b : c`. The outer `Option` is a syntax error, the inner "unknown".
    fn choice(&mut self) -> Option<Option<f64>> {
        self.depth += 1;
        if self.depth > 40 {
            return None;
        }
        let c = self.level(0)?;
        let out = if self.eat("?") {
            let a = self.choice()?;
            if !self.eat(":") {
                return None;
            }
            let b = self.choice()?;
            match c {
                Some(c) if c != 0.0 => a,
                Some(_) => b,
                None => None,
            }
        } else {
            c
        };
        self.depth -= 1;
        Some(out)
    }
    fn level(&mut self, n: usize) -> Option<Option<f64>> {
        if n == LEVELS.len() {
            return self.atom();
        }
        let mut a = self.level(n + 1)?;
        'more: loop {
            for op in LEVELS[n] {
                if self.eat(op) {
                    let b = self.level(n + 1)?;
                    a = apply(op, a, b);
                    continue 'more;
                }
            }
            return Some(a);
        }
    }
    fn atom(&mut self) -> Option<Option<f64>> {
        if self.eat("!") {
            return Some(self.atom()?.map(|v| f64::from(v == 0.0)));
        }
        if self.eat("-") {
            return Some(self.atom()?.map(|v| -v));
        }
        if self.eat("(") {
            let v = self.choice()?;
            return self.eat(")").then_some(v);
        }
        self.space();
        let start = self.at;
        while self.at < self.s.len() && (self.s[self.at].is_ascii_alphanumeric() || b"_.".contains(&self.s[self.at])) {
            self.at += 1;
        }
        let word = std::str::from_utf8(&self.s[start..self.at]).ok()?;
        if word.is_empty() {
            return None;
        }
        if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return Some(Some(word.parse().ok()?));
        }
        if self.eat("(") {
            // A function this app does not provide: the result is unknown.
            let mut open = 1;
            while open > 0 {
                match self.s.get(self.at)? {
                    b'(' => open += 1,
                    b')' => open -= 1,
                    _ => {}
                }
                self.at += 1;
            }
            return Some(None);
        }
        Some((self.value)(word))
    }
}

fn apply(op: &str, a: Option<f64>, b: Option<f64>) -> Option<f64> {
    let truth = |b: bool| Some(f64::from(b));
    // One side can settle `||` and `&&` even when the other is unknown.
    match op {
        "||" if a.is_some_and(|v| v != 0.0) || b.is_some_and(|v| v != 0.0) => return Some(1.0),
        "&&" if a == Some(0.0) || b == Some(0.0) => return Some(0.0),
        _ => {}
    }
    let (a, b) = (a?, b?);
    match op {
        "||" => truth(a != 0.0 || b != 0.0),
        "&&" => truth(a != 0.0 && b != 0.0),
        "==" | "=" => truth((a - b).abs() < 1e-9),
        "!=" => truth((a - b).abs() >= 1e-9),
        "<" => truth(a < b),
        ">" => truth(a > b),
        "<=" => truth(a <= b),
        ">=" => truth(a >= b),
        "|" => Some(((a as i64) | (b as i64)) as f64),
        "^" => Some(((a as i64) ^ (b as i64)) as f64),
        "&" => Some(((a as i64) & (b as i64)) as f64),
        "<<" => Some(((a as i64) << (b as i64).clamp(0, 63)) as f64),
        ">>" => Some(((a as i64) >> (b as i64).clamp(0, 63)) as f64),
        "+" => Some(a + b),
        "-" => Some(a - b),
        "*" => Some(a * b),
        "/" => (b != 0.0).then(|| a / b),
        "%" => (b != 0.0).then(|| a % b),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) const SAMPLE: &str = r#"
[MegaTune]
   signature = "Demo 1" ; comment
[SettingGroups]
   settingGroup = units, "Units"
      settingOption = FAHRENHEIT, "F"
      settingOption = CELSIUS, "C"
#define LIST = "3", "4", "6"
#set FAHRENHEIT
#unset CELSIUS
[PcVariables]
   mode = bits, U08, [0:0], "Normal", "Expanded"
   old = bits, U08, 188[0:0], "Off", "On"
[Constants]
   page = 1
   reqFuel = scalar, U16, 0, "ms", 0.1, 0, 0.0, 25.5, 1
   cyl = bits, U08, 2, [0:3], "INVALID", $LIST
#if CELSIUS
   clt = scalar, S16, 3, "C", 0.05555, -320, -40, {hot}, 1
#else
   clt = scalar, S16, 3, "F", 0.1, 0, -40, {hot}, 1
#endif
   veTable1 = array, U08, 5, [3x2], "%", 1, 0, 0, 255, 0
   frpm_table1 = array, U16, 11, [ 3], "RPM", 1, 0, 0, 15000, 0
   fmap_table1 = array, S16, 17, [ 2], {bitStringValue(cyl, mode + 1)}, 0.1, 0, 0, 700, 1
[Menu]
   menu = "&Fuel"
      subMenu = injector, "&Injector", 0, { reqFuel > 1 }
      subMenu = std_separator
      subMenu = ve1Tbl, "VE Table"
[UserDefined]
   dialog = injector, "Injector"
      field = "Required fuel", reqFuel
      field = "Cylinders", cyl, { reqFuel > 1 }
      field = "A note"
      commandButton = "Test injector", cmd_test_inj1, { reqFuel > 1 }
[TableEditor]
   table = ve1Tbl, ve1Map, "VE Table 1", 1
      xBins = frpm_table1, rpm
      yBins = fmap_table1, fuelload
      zBins = veTable1
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_settings_menus_and_tables() {
        let d = EcuDef::parse(SAMPLE, &["CELSIUS".into()]).unwrap();
        assert_eq!(d.signatures, ["Demo 1"]);
        assert_eq!(d.constants["old"].options, ["Off", "On"]);
        assert_eq!(d.constants["clt"].units, "C");
        assert_eq!(d.constants["cyl"].options, ["INVALID", "3", "4", "6"]);
        assert_eq!((d.constants["veTable1"].cols, d.constants["veTable1"].rows), (3, 2));
        assert_eq!((d.constants["frpm_table1"].cols, d.constants["frpm_table1"].rows), (1, 3));
        assert_eq!(d.menus[0].title, "Fuel");
        assert_eq!(d.menus[0].items.len(), 3);
        assert_eq!(d.menus[0].items[0].enable.as_deref(), Some("reqFuel > 1"));
        assert_eq!(d.dialogs["injector"].parts.len(), 4);
        // The condition after the command greys a button; it does not hide it.
        assert!(matches!(&d.dialogs["injector"].parts[3], Part::Button { label, visible: None, .. } if label == "Test injector"));
        assert_eq!(d.tables[0].z, "veTable1");
        assert_eq!(EcuDef::parse(SAMPLE, &[]).unwrap().constants["clt"].units, "F");
    }

    #[test]
    fn expressions() {
        let v = |n: &str| (n == "a").then_some(3.0);
        let e = |s: &str| eval(s, &v);
        assert_eq!(e("a == 3 && !(a > 5)"), Some(1.0));
        assert_eq!(e("a = 3"), Some(1.0));
        assert_eq!(e("(120000/a) - (a / 0.128)"), Some(40000.0 - 23.4375));
        assert_eq!(e("unknown || a"), Some(1.0));
        assert_eq!(e("unknown && a"), None);
        assert_eq!(e("a ? a + 1 : 0"), Some(4.0));
        assert_eq!(e("a & 2 | 4"), Some(6.0));
        assert_eq!(e("foo(a, 2)"), None);
    }
}
