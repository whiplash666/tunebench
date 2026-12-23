//! The words on screen, in Polish or English. The English text is the key: a
//! text with no translation is shown as it is.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Polish unless the person picks English. Tests read the English texts.
static POLISH: AtomicBool = AtomicBool::new(!cfg!(test));

const TABLES: [&str; 2] = [include_str!("../lang/pl.txt"), include_str!("../lang/pl_definition.txt")];

pub fn polish() -> bool {
    POLISH.load(Ordering::Relaxed)
}

pub fn set_polish(on: bool) {
    POLISH.store(on, Ordering::Relaxed);
}

fn words() -> &'static HashMap<&'static str, &'static str> {
    static WORDS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    WORDS.get_or_init(|| {
        let mut map = HashMap::new();
        for line in TABLES.iter().flat_map(|t| t.lines()).filter(|l| !l.starts_with('#')) {
            if let Some((english, polish)) = line.split_once('\t') {
                // The app's own table comes first and wins.
                map.entry(english).or_insert(polish);
            }
        }
        map
    })
}

fn lookup(text: &str) -> Option<&'static str> {
    words().get(text).copied()
}

/// `text` in the chosen language.
pub fn tr(text: &str) -> &str {
    if !polish() {
        return text;
    }
    if let Some(found) = lookup(text) {
        return found;
    }
    // Definition files pad some labels with spaces.
    lookup(text.trim()).unwrap_or(text)
}

/// A text with `{}` gaps, translated and then filled in.
pub fn trf(template: &str, values: &[&dyn Display]) -> String {
    let mut parts = tr(template).split("{}");
    let mut out = parts.next().unwrap_or_default().to_string();
    for (i, part) in parts.enumerate() {
        if let Some(v) = values.get(i) {
            out.push_str(&v.to_string());
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every translation must have as many gaps as its English text.
    #[test]
    fn translations_keep_their_gaps() {
        for line in TABLES.iter().flat_map(|t| t.lines()).filter(|l| !l.starts_with('#') && !l.is_empty()) {
            let (english, polish) = line.split_once('\t').expect(line);
            assert_eq!(english.matches("{}").count(), polish.matches("{}").count(), "{line}");
        }
    }
}
