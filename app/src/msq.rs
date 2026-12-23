//! `.msq` tune files: XML holding one value per setting.
//!
//! Saving rewrites only the values that changed; everything else stays byte for
//! byte as it was. The rules followed are listed in MECHANICS.md.

use crate::lang::{tr, trf};
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    /// Row by row; a single setting has one number.
    Numbers(Vec<f64>),
    /// Written between double quotes: a choice or a piece of text.
    Text(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// Kept by the tuning program rather than on the engine computer.
    pub pc: bool,
    pub units: Option<String>,
    pub digits: Option<usize>,
    pub rows: usize,
    pub cols: usize,
    pub value: Value,
    /// The value as it was last read or saved.
    pub saved: Value,
    /// Rows and columns as last read or saved.
    saved_shape: (usize, usize),
    /// Where the element's contents sit in the file text.
    content: Range<usize>,
    element: Range<usize>,
}

impl Entry {
    pub fn numbers(&self) -> Option<&[f64]> {
        match &self.value {
            Value::Numbers(n) => Some(n),
            Value::Text(_) => None,
        }
    }
    pub fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Text(t) => Some(t),
            Value::Numbers(_) => None,
        }
    }
    pub fn changed(&self) -> bool {
        self.value != self.saved
    }
}

#[derive(Debug)]
pub struct Msq {
    source: String,
    utf8: bool,
    pub signature: String,
    pub firmware_info: String,
    pub file_format: String,
    pub author: String,
    pub write_date: String,
    pub comment: String,
    saved_comment: String,
    /// Project options such as `FAHRENHEIT`; they switch parts of the definition.
    pub settings: Vec<String>,
    pub entries: Vec<Entry>,
    /// Where each name sits in `entries`.
    names: HashMap<String, usize>,
}

fn decode(bytes: &[u8]) -> (String, bool) {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(100)]).to_ascii_lowercase();
    if head.contains("utf-8") {
        (String::from_utf8_lossy(bytes).into_owned(), true)
    } else {
        // The files say ISO-8859-1: every byte is one character.
        (bytes.iter().map(|&b| b as char).collect(), false)
    }
}

/// Numbers the way the files write them: whole values keep a `.0`.
pub fn number(v: f64) -> String {
    let v = (v * 1e7).round() / 1e7;
    if v == 0.0 {
        "0.0".into()
    } else if v.abs() < 1e-3 || v.abs() >= 1e7 {
        // Very small and very large numbers are written like `1.0E-4`.
        let e = format!("{v:e}");
        let (digits, power) = e.split_once('e').unwrap_or((&e, "0"));
        let point = if digits.contains('.') { "" } else { ".0" };
        format!("{digits}{point}E{power}")
    } else if v == v.trunc() && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn escape(s: &str, attribute: bool, utf8: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' if attribute => out.push_str("&#9;"),
            c if !utf8 && c as u32 > 255 => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn parse_value(text: &str) -> Option<Value> {
    let t = text.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return Some(Value::Text(t[1..t.len() - 1].to_string()));
    }
    let numbers: Result<Vec<f64>, _> = t.split_whitespace().map(str::parse::<f64>).collect();
    match numbers {
        Ok(n) if !n.is_empty() => Some(Value::Numbers(n)),
        _ => Some(Value::Text(t.to_string())),
    }
}

impl Msq {
    pub fn parse(bytes: &[u8]) -> Result<Msq, String> {
        let (source, utf8) = decode(bytes);
        let doc = roxmltree::Document::parse(&source).map_err(|e| trf("This .msq file is damaged ({}).", &[&e]))?;
        let root = doc.root_element();
        if root.tag_name().name() != "msq" {
            return Err(tr("This is not an .msq tune file.").into());
        }
        let mut m = Msq {
            source: String::new(),
            utf8,
            signature: String::new(),
            firmware_info: String::new(),
            file_format: String::new(),
            author: String::new(),
            write_date: String::new(),
            comment: String::new(),
            saved_comment: String::new(),
            settings: vec![],
            entries: vec![],
            names: HashMap::new(),
        };
        for node in root.descendants().filter(|n| n.is_element()) {
            let attr = |a: &str| node.attribute(a).unwrap_or("").to_string();
            match node.tag_name().name() {
                "bibliography" => {
                    m.author = attr("author");
                    m.write_date = attr("writeDate");
                    m.comment = attr("tuneComment");
                }
                "versionInfo" => {
                    m.signature = attr("signature");
                    m.file_format = attr("fileFormat");
                    m.firmware_info = percent_decode(&attr("firmwareInfo"));
                }
                "setting" => m.settings.push(attr("name")),
                tag @ ("constant" | "pcVariable") => {
                    let name = attr("name");
                    if name.is_empty() {
                        continue;
                    }
                    let text: String = node.children().filter_map(|c| c.text()).collect();
                    let Some(value) = parse_value(&text) else { continue };
                    let count = match &value {
                        Value::Numbers(n) => n.len(),
                        Value::Text(_) => 1,
                    };
                    let dim = |a: &str| node.attribute(a).and_then(|v| v.parse::<usize>().ok());
                    let cols = dim("cols").unwrap_or(1).max(1);
                    let rows = dim("rows").unwrap_or(count / cols).max(1);
                    let element = node.range();
                    let content = match (node.first_child(), node.last_child()) {
                        (Some(a), Some(b)) => a.range().start..b.range().end,
                        // An empty element is rewritten as a whole.
                        _ => element.start..element.start,
                    };
                    m.entries.push(Entry {
                        name,
                        pc: tag == "pcVariable",
                        units: node.attribute("units").map(str::to_string),
                        digits: dim("digits"),
                        rows,
                        cols,
                        saved: value.clone(),
                        saved_shape: (rows, cols),
                        value,
                        content,
                        element,
                    });
                }
                _ => {}
            }
        }
        if m.entries.is_empty() {
            return Err(tr("This .msq file holds no settings.").into());
        }
        for (i, e) in m.entries.iter().enumerate() {
            m.names.entry(e.name.clone()).or_insert(i);
        }
        m.saved_comment = m.comment.clone();
        m.source = source;
        Ok(m)
    }

    pub fn load(path: &Path) -> Result<Msq, String> {
        let bytes = std::fs::read(path).map_err(|e| trf("Could not open the file: {}", &[&e]))?;
        Msq::parse(&bytes)
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    pub fn dirty(&self) -> bool {
        self.comment != self.saved_comment || self.entries.iter().any(Entry::changed)
    }

    pub fn changed_count(&self) -> usize {
        self.entries.iter().filter(|e| e.changed()).count()
    }

    pub fn revert(&mut self) {
        for e in &mut self.entries {
            e.value = e.saved.clone();
            (e.rows, e.cols) = e.saved_shape;
        }
        self.comment = self.saved_comment.clone();
    }

    fn contents(&self, e: &Entry, newline: &str) -> String {
        match &e.value {
            Value::Text(t) => format!("\"{}\"", escape(t, false, self.utf8)),
            Value::Numbers(n) if n.len() == 1 && e.rows * e.cols <= 1 => number(n[0]),
            Value::Numbers(n) => {
                let mut s = String::from(newline);
                for row in n.chunks(e.cols.max(1)) {
                    s.push_str("         ");
                    for v in row {
                        s.push_str(&number(*v));
                        s.push(' ');
                    }
                    s.push_str(newline);
                }
                s.push_str("      ");
                s
            }
        }
    }

    /// The file as it would be saved. With nothing changed it is the original.
    pub fn to_bytes(&self, author: &str, date: &str) -> Vec<u8> {
        let newline = if self.source.contains("\r\n<constant") { "\r\n" } else { "\n" };
        let mut edits: Vec<(Range<usize>, String)> = vec![];
        for e in self.entries.iter().filter(|e| e.changed()) {
            if (e.rows, e.cols) != e.saved_shape {
                // The size lives in the attributes, so write the element afresh.
                let tag = if e.pc { "pcVariable" } else { "constant" };
                let mut open = format!("<{tag} cols=\"{}\"", e.cols);
                if let Some(d) = e.digits {
                    open.push_str(&format!(" digits=\"{d}\""));
                }
                open.push_str(&format!(" name=\"{}\" rows=\"{}\"", escape(&e.name, true, self.utf8), e.rows));
                if let Some(u) = &e.units {
                    open.push_str(&format!(" units=\"{}\"", escape(u, true, self.utf8)));
                }
                edits.push((e.element.clone(), format!("{open}>{}</{tag}>", self.contents(e, newline))));
            } else if e.content.is_empty() {
                let tag = if e.pc { "pcVariable" } else { "constant" };
                let text = self.contents(e, newline);
                let name = escape(&e.name, true, self.utf8);
                edits.push((e.element.clone(), format!("<{tag} name=\"{name}\">{text}</{tag}>")));
            } else {
                edits.push((e.content.clone(), self.contents(e, newline)));
            }
        }
        if self.dirty() {
            if let Ok(doc) = roxmltree::Document::parse(&self.source) {
                if let Some(b) = doc.root_element().children().find(|n| n.tag_name().name() == "bibliography") {
                    let mut tag = String::from("<bibliography");
                    let mut put = |k: &str, v: &str| tag.push_str(&format!(" {k}=\"{}\"", escape(v, true, self.utf8)));
                    put("author", author);
                    if !self.comment.is_empty() || b.attribute("tuneComment").is_some() {
                        put("tuneComment", &self.comment);
                    }
                    put("writeDate", date);
                    tag.push_str("/>");
                    edits.push((b.range(), tag));
                }
            }
        }
        edits.sort_by_key(|e| e.0.start);
        let mut out = String::with_capacity(self.source.len());
        let mut at = 0;
        for (range, text) in edits {
            out.push_str(&self.source[at..range.start]);
            out.push_str(&text);
            at = range.end;
        }
        out.push_str(&self.source[at..]);
        if self.utf8 {
            out.into_bytes()
        } else {
            out.chars().map(|c| u8::try_from(c as u32).unwrap_or(b'?')).collect()
        }
    }

    /// Write the file, keeping the one it replaces as `name.msq.bak`.
    pub fn save(&mut self, path: &Path, author: &str, date: &str) -> Result<(), String> {
        let bytes = self.to_bytes(author, date);
        // Check the result reads back before touching anything on disk.
        let back = Msq::parse(&bytes)?;
        let fail = |e: std::io::Error| trf("Could not save: {}", &[&e]);
        if path.exists() {
            let mut bak = path.as_os_str().to_owned();
            bak.push(".bak");
            std::fs::copy(path, bak).map_err(fail)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        std::fs::write(&tmp, &bytes).map_err(fail)?;
        std::fs::rename(&tmp, path).map_err(fail)?;
        *self = back;
        Ok(())
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(if b[i] == b'+' { b' ' } else { b[i] });
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The time as the files write it, e.g. `Mon Dec 21 22:30:00 UTC 2026`.
/// Year, month, day, hour, minute and second.
pub fn calendar(seconds_since_1970: u64) -> [i64; 6] {
    let days = (seconds_since_1970 / 86_400) as i64;
    let t = seconds_since_1970 % 86_400;
    // Days to calendar date (proleptic Gregorian, eras of 400 years).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    [year, month as i64, day as i64, (t / 3600) as i64, (t / 60 % 60) as i64, (t % 60) as i64]
}

pub fn date_text(seconds_since_1970: u64) -> String {
    let [year, month, day, hour, minute, second] = calendar(seconds_since_1970);
    let days = (seconds_since_1970 / 86_400) as i64;
    const DAY: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTH: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{} {} {day:02} {hour:02}:{minute:02}:{second:02} UTC {year}",
        DAY[(days % 7) as usize],
        MONTH[(month - 1) as usize],
    )
}

#[cfg(test)]
pub(crate) const SAMPLE: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n",
    "<msq xmlns=\"http://www.msefi.com/:msq\">\n",
    "<bibliography author=\"someone\" tuneComment=\"first&#10;line\" writeDate=\"then\"/>\n",
    "<versionInfo fileFormat=\"5.0\" firmwareInfo=\"Demo+1%2E0\" nPages=\"1\" signature=\"Demo 1\"/>\n",
    "<page>\n<pcVariable name=\"mode\">\"Normal\"</pcVariable>\n</page>\n",
    "<page number=\"0\" size=\"64\">\n",
    "<constant digits=\"1\" name=\"reqFuel\" units=\"ms\">12.3</constant>\n",
    "<constant name=\"cyl\">\"4\"</constant>\n",
    "<constant cols=\"3\" digits=\"0\" name=\"veTable1\" rows=\"2\" units=\"%\">\n",
    "         30.0 40.0 50.0 \n         35.0 45.0 55.0 \n      </constant>\n",
    "<constant cols=\"1\" digits=\"0\" name=\"frpm_table1\" rows=\"3\" units=\"RPM\">\n",
    "         500.0 \n         3000.0 \n         6000.0 \n      </constant>\n",
    "<constant cols=\"1\" digits=\"0\" name=\"fmap_table1\" rows=\"2\" units=\"kPa\">\n",
    "         40.0 \n         100.0 \n      </constant>\n",
    "</page>\n<settings><setting name=\"CELSIUS\" value=\"CELSIUS\"/></settings>\n</msq>\n",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_leaves_untouched_files_identical() {
        let m = Msq::parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(m.signature, "Demo 1");
        assert_eq!(m.firmware_info, "Demo 1.0");
        assert_eq!(m.comment, "first\nline");
        assert_eq!(m.settings, ["CELSIUS"]);
        let ve = &m.entries[m.index("veTable1").unwrap()];
        assert_eq!((ve.rows, ve.cols), (2, 3));
        assert_eq!(ve.numbers().unwrap()[3], 35.0);
        assert!(!m.dirty());
        assert_eq!(m.to_bytes("x", "y"), SAMPLE.as_bytes());
    }

    #[test]
    fn writes_numbers_the_way_the_files_do() {
        assert_eq!(number(12.0), "12.0");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(0.0001), "1.0E-4");
        assert_eq!(number(12_500_000.0), "1.25E7");
    }

    #[test]
    fn changes_only_what_was_edited() {
        let mut m = Msq::parse(SAMPLE.as_bytes()).unwrap();
        let ve = m.index("veTable1").unwrap();
        m.entries[ve].value = Value::Numbers(vec![31.0, 40.0, 50.0, 35.0, 45.0, 55.5]);
        let out = String::from_utf8(m.to_bytes("me", "now")).unwrap();
        assert!(out.contains("         31.0 40.0 50.0 \n         35.0 45.0 55.5 \n      </constant>"));
        assert!(out.contains("<bibliography author=\"me\" tuneComment=\"first&#10;line\" writeDate=\"now\"/>"));
        assert!(out.contains(">12.3</constant>"));
        let back = Msq::parse(out.as_bytes()).unwrap();
        assert_eq!(back.entries[ve].value, m.entries[ve].value);
    }

    #[test]
    fn latin1_survives_a_round_trip() {
        let mut bytes = SAMPLE.replace("\"ms\"", "\"X\"").into_bytes();
        let at = bytes.iter().position(|&b| b == b'X').unwrap();
        bytes[at] = 0xB0;
        let mut m = Msq::parse(&bytes).unwrap();
        assert_eq!(m.entries[m.index("reqFuel").unwrap()].units.as_deref(), Some("°"));
        let i = m.index("cyl").unwrap();
        m.entries[i].value = Value::Text("6 °".into());
        let out = m.to_bytes("a", "b");
        assert!(out.windows(5).any(|w| w == b"\"6 \xB0\""));
        assert!(out.contains(&0xB0));
    }

    #[test]
    fn dates() {
        assert_eq!(date_text(0), "Thu Jan 01 00:00:00 UTC 1970");
        assert_eq!(date_text(1_797_892_200), "Mon Dec 21 22:30:00 UTC 2026");
    }
}
