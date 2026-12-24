//! Round dial gauges and the indicator lights under them.

use crate::channels::Ch;
use crate::lang::tr;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};
use std::f32::consts::PI;

// The dial runs clockwise from just past "seven o'clock" round to "five o'clock".
const START: f32 = 2.0 * PI / 3.0;
const SWEEP: f32 = 5.0 * PI / 3.0;

/// What one gauge shows and how its scale is laid out.
pub struct Dial {
    pub title: String,
    pub units: String,
    pub min: f32,
    pub max: f32,
    /// Low danger, low warning, high warning, high danger.
    pub zones: [f32; 4],
    pub decimals: usize,
}

impl Dial {
    pub fn of(ch: Ch) -> Dial {
        let s = ch.spec();
        Dial {
            title: s.name.to_string(),
            units: s.units.to_string(),
            min: s.min,
            max: s.max,
            zones: s.zones,
            decimals: s.decimals,
        }
    }
}

fn polar(c: Pos2, r: f32, a: f32) -> Pos2 {
    pos2(c.x + r * a.cos(), c.y + r * a.sin())
}

fn arc(p: &Painter, c: Pos2, r: f32, a0: f32, a1: f32, stroke: Stroke) {
    let steps = (((a1 - a0).abs() / 0.05).ceil() as usize).max(2);
    let pts = (0..=steps).map(|i| polar(c, r, a0 + (a1 - a0) * i as f32 / steps as f32)).collect();
    p.add(Shape::line(pts, stroke));
}

// The original's proportions, as shares of the dial's radius (MECHANICS.md,
// "Gauge drawing").
const BEZEL: f32 = 0.0695;
const EDGE: f32 = 0.983 - 2.0 * BEZEL;
/// The least angle between two numbered ticks, in degrees.
const LEAST_SPACING: i64 = 18;

/// The step between numbered ticks: a tenth of the span's power of ten,
/// doubled until they are far enough apart.
fn tick_step(span: f64) -> f64 {
    let mut step = 10f64.powi(span.log10().round() as i32 - 1);
    loop {
        let count = (span / step) as i64;
        if count <= 0 || 300 / count >= LEAST_SPACING {
            return step;
        }
        step *= 2.0;
    }
}

/// The numbers round the dial and, for large scales, how many noughts were cut
/// from them.
fn numbers(min: f32, max: f32) -> (Vec<(f32, String)>, usize) {
    let (min, max) = (f64::from(min), f64::from(max));
    let step = tick_step(max - min);
    let first = if max > 2.0 { min.round() } else { (min * 10.0).round() / 10.0 };
    let mut count = (max - min) / step;
    if first > min {
        count -= 1.0;
    }
    let mut noughts = 0;
    let labels = (0..=(count + 1e-6).floor() as usize)
        .map(|k| {
            let v = first + k as f64 * step;
            let mut text = if max > 2.0 { format!("{v:.0}") } else { format!("{v:.1}") };
            if max > 999.0 && k >= 1 {
                let kept = text.trim_end_matches('0').len();
                let cut = if k == 1 { text.len() - kept } else { noughts.min(text.len() - kept) };
                if k == 1 {
                    noughts = cut;
                }
                text.truncate(text.len() - cut);
            }
            (v as f32, text)
        })
        .collect();
    (labels, noughts)
}

/// Small ticks per numbered one, by the dial's size on screen.
fn minor_per_major(size: f32) -> usize {
    match size {
        s if s > 450.0 => 5,
        s if s > 325.0 => 4,
        s if s <= 175.0 => 1,
        _ => 2,
    }
}

/// A long title breaks at the first space past its first third.
fn title_lines(title: &str) -> (&str, Option<&str>) {
    let count = title.chars().count();
    if count > 13 {
        let third = title.char_indices().nth(count / 3).map_or(0, |(i, _)| i);
        if let Some(at) = title[third..].find(' ') {
            return (&title[..third + at], Some(&title[third + at + 1..]));
        }
    }
    (title, None)
}

/// Where a needle moves to, `seconds` after it was at `from`: it eases towards
/// the reading over 60 ms, and jumps after a quarter of a second without one.
pub fn smooth(from: Option<f32>, to: f32, seconds: f64) -> f32 {
    const EASE: f64 = 0.060;
    match from {
        Some(from) if (0.0..0.250).contains(&seconds) => {
            ((f64::from(to) * seconds + f64::from(from) * EASE) / (seconds + EASE)) as f32
        }
        _ => to,
    }
}

/// `value` is `None` when the engine computer does not report this gauge's
/// value; `needle` is where the needle has got to on its way there.
pub fn draw(p: &Painter, rect: Rect, dial: &Dial, value: Option<f32>, needle: Option<f32>, online: bool) {
    let value = value.filter(|v| v.is_finite());
    let c = rect.center();
    let r = (rect.width().min(rect.height()) / 2.0 - 1.0).max(20.0);
    let span = (dial.max - dial.min).max(1e-6);
    let [low_danger, low_warn, high_warn, high_danger] = dial.zones;

    // Chrome ring, black face, as on a classic instrument. Only a value past
    // the high danger mark colours the face.
    let face_r = r * (1.0 - 2.0 * BEZEL);
    p.circle_filled(c, r, Color32::from_gray(34));
    // The ring catches the light from above: bright at the top, dim below.
    let ring = r * (1.0 - BEZEL * 0.9);
    for i in 0..72 {
        let a0 = 2.0 * PI * i as f32 / 72.0;
        let a1 = 2.0 * PI * (i + 1) as f32 / 72.0;
        let light = (-(a0 + 0.6).sin()).abs().powi(2) * 0.55 + (1.0 - a0.sin()) * 0.22;
        let grey = (62.0 + 130.0 * light.clamp(0.0, 1.0)) as u8;
        let colour = Color32::from_rgb(grey, grey, grey.saturating_sub(5));
        p.line_segment([polar(c, ring, a0), polar(c, ring, a1)], Stroke::new(r * BEZEL * 1.1, colour));
    }
    let over = online && value.is_some_and(|v| v > high_danger);
    let face = if over { Color32::from_rgb(120, 16, 12) } else { Color32::from_rgb(16, 16, 17) };
    p.circle_filled(c, face_r, face);
    for (i, shade) in [150u8, 100, 60, 34, 16].into_iter().enumerate() {
        let inset = r * 0.016 * (i as f32 + 0.5);
        p.circle_stroke(c, face_r - inset, Stroke::new(r * 0.017, Color32::from_black_alpha(shade)));
    }
    p.circle_stroke(c, face_r, Stroke::new(r * 0.014, Color32::from_gray(8)));
    p.circle_stroke(c, r * 0.997, Stroke::new(r * 0.012, Color32::from_gray(10)));

    let angle = |v: f32| START + SWEEP * ((v - dial.min) / span).clamp(0.0, 1.0);
    let band = |from: f32, to: f32, colour: Color32| {
        let (from, to) = (from.max(dial.min), to.min(dial.max));
        if from < to {
            arc(p, c, r * 0.815, angle(from), angle(to), Stroke::new(r * 0.04, colour));
        }
    };
    let yellow = Color32::from_rgb(196, 148, 38);
    let red = Color32::from_rgb(168, 34, 28);
    band(high_warn, high_danger, yellow);
    band(high_danger, dial.max, red);
    band(low_danger, low_warn, yellow);
    band(dial.min, low_danger, red);

    let ink = Color32::from_rgb(232, 224, 202);
    let (labels, noughts) = numbers(dial.min, dial.max);
    let step = tick_step(f64::from(span)) as f32;
    let per = minor_per_major(rect.width().max(rect.height()));
    if let Some(&(first, _)) = labels.first() {
        for k in 0..=(labels.len() - 1) * per {
            if k % per != 0 {
                let a = angle(first + step * k as f32 / per as f32);
                let ends = [polar(c, r * (EDGE - 0.04), a), polar(c, r * (EDGE - 0.01), a)];
                p.line_segment(ends, Stroke::new(2.0, ink));
            }
        }
    }
    // Text sizes follow the face, as the original's do.
    let inner = 2.0 * r * (1.0 - BEZEL);
    let small = (inner / 14.0 + 1.0).clamp(7.0, 30.0);
    let small_font = FontId::proportional(small);
    let half_tick = 0.6f32.to_radians();
    for (v, label) in &labels {
        let a = angle(*v);
        let wedge = vec![
            polar(c, r * (EDGE - 0.07), a - half_tick),
            polar(c, r * EDGE, a - half_tick),
            polar(c, r * EDGE, a + half_tick),
            polar(c, r * (EDGE - 0.07), a + half_tick),
        ];
        p.add(Shape::convex_polygon(wedge, ink, Stroke::new(0.5, ink)));
        let at = polar(c, r * (EDGE - 0.14 - 0.02 * label.len() as f32), a);
        p.text(at, Align2::CENTER_CENTER, label, small_font.clone(), ink);
    }

    // The title, at most half the dial wide.
    let mut size = 0.85 * (inner / 12.0 + 1.0).clamp(8.0, 34.0);
    let shown_title = tr(&dial.title);
    let (first_line, second_line) = title_lines(shown_title);
    let width = |text: &str, size: f32| p.layout_no_wrap(text.to_string(), FontId::proportional(size), ink).size().x;
    while size > 7.0 && width(first_line, size).max(second_line.map_or(0.0, |t| width(t, size))) > r {
        size *= 0.9;
    }
    let title_font = FontId::proportional(size);
    let top = c.y - r * if second_line.is_some() { EDGE - 0.6 + BEZEL } else { EDGE - 0.66 + BEZEL };
    p.text(pos2(c.x, top - size * 0.36), Align2::CENTER_CENTER, first_line, title_font.clone(), ink);
    if let Some(line) = second_line {
        p.text(pos2(c.x, top + size * 0.74), Align2::CENTER_CENTER, line, title_font, ink);
    }
    if noughts > 0 {
        let factor = format!("x1{}", "0".repeat(noughts));
        let at = pos2(c.x, top - size * 1.3 - size * 0.25);
        p.text(at, Align2::CENTER_CENTER, factor, FontId::proportional(size * 0.75), ink);
    }

    let shown = match value {
        Some(v) if online => Some(v),
        // With nothing connected the gauge reads nought, or the end of its
        // scale nearest to nought.
        _ if !online => Some(0.0f32.max(dial.min).min(dial.max)),
        _ => None,
    };
    let text = shown.map_or_else(|| "---".into(), |v| format!("{:.*}", dial.decimals, v));
    let low = c.y + r * (0.55 - EDGE - BEZEL).abs() - small * 0.36;
    p.text(pos2(c.x, low), Align2::CENTER_CENTER, text, small_font.clone(), ink);
    // Kept narrow enough to stay clear of the numbers at the foot of the scale.
    let units = tr(&dial.units);
    let fit = (r * 0.4 / width(units, small).max(1.0)).min(1.0);
    p.text(pos2(c.x, low + small * 1.1), Align2::CENTER_CENTER, units, FontId::proportional(small * fit), ink);

    if let Some(v) = shown.map(|v| needle.filter(|_| online).unwrap_or(v)) {
        // The needle may rest a little past either end of the scale.
        let a = START + SWEEP * ((v - dial.min) / span).clamp(-0.02, 1.02);
        let side = vec2(-a.sin(), a.cos()) * (r * 0.028);
        let needle = vec![
            polar(c, r * 0.81, a),
            polar(c, r * 0.3, a) + side,
            polar(c, -r * 0.16, a) + side * 0.6,
            polar(c, -r * 0.16, a) - side * 0.6,
            polar(c, r * 0.3, a) - side,
        ];
        p.add(Shape::convex_polygon(needle, Color32::from_rgb(226, 98, 30), Stroke::NONE));
    }
    // The hub cap.
    p.circle_filled(c, r * 0.128, Color32::from_gray(30));
    p.circle_stroke(c, r * 0.128, Stroke::new(r * 0.012, Color32::from_gray(96)));
    p.circle_filled(c - vec2(r, r) * 0.03, r * 0.045, Color32::from_gray(58));
}

/// A colour as definition files name them.
pub fn named(colour: &str) -> Color32 {
    match colour.to_ascii_lowercase().as_str() {
        "white" => Color32::from_rgb(214, 208, 192),
        "red" => Color32::from_rgb(168, 44, 34),
        "yellow" => Color32::from_rgb(202, 162, 46),
        "green" => Color32::from_rgb(74, 138, 72),
        "blue" => Color32::from_rgb(70, 110, 225),
        "cyan" => Color32::from_rgb(70, 210, 220),
        "magenta" => Color32::from_rgb(210, 80, 200),
        "orange" => Color32::from_rgb(240, 160, 50),
        "gray" | "grey" => Color32::from_rgb(140, 140, 140),
        _ => Color32::from_rgb(20, 20, 20),
    }
}

/// One indicator light. `colours` are (background, text); `None` means its
/// state is not known.
pub struct Light {
    pub text: String,
    pub colours: Option<(Color32, Color32)>,
}

impl Light {
    /// A light of the app's own: white while off, `colour` while on.
    pub fn simple(on: Option<bool>, off: &str, lit: &str, colour: &str) -> Light {
        Light {
            text: if on == Some(true) { lit } else { off }.to_string(),
            colours: on.map(|on| (named(if on { colour } else { "white" }), named("black"))),
        }
    }
}

/// Rows of lights: one for every fourteen started, and two once there are
/// more than fourteen.
fn light_rows(count: usize) -> usize {
    let rows = count / 14 + 1;
    if count == 14 {
        1
    } else {
        rows
    }
}

/// How tall the grid of lights is under gauges in an area this tall: each row
/// takes 0.031 of it.
pub fn lights_height(count: usize, height: f32) -> f32 {
    light_rows(count) as f32 * (height * 0.031).max(16.0)
}

pub fn lights(p: &Painter, area: Rect, lights: &[Light], online: bool) {
    if lights.is_empty() {
        return;
    }
    let rows = light_rows(lights.len());
    let columns = lights.len().div_ceil(rows);
    let (w, h) = (area.width() / columns as f32, area.height() / rows as f32);
    // A light that is off (white, in the definition's terms) stays dark, and
    // one whose state is unknown is darker still.
    let off = (Color32::from_rgb(30, 29, 27), Color32::from_rgb(150, 144, 130));
    let unknown = if online { (Color32::from_gray(20), Color32::from_gray(92)) } else { off };
    let font = FontId::proportional((h * 0.66).clamp(9.0, 16.0));
    for (i, light) in lights.iter().enumerate() {
        let cell = Rect::from_min_size(area.min + vec2((i % columns) as f32 * w, (i / columns) as f32 * h), vec2(w, h))
            .shrink(1.0);
        let (back, ink) = match light.colours {
            Some((back, _)) if back == named("white") => off,
            Some(colours) => colours,
            None => unknown,
        };
        p.rect_filled(cell, 1.0, back);
        p.rect_stroke(cell, 1.0, Stroke::new(1.0, Color32::from_rgb(70, 66, 56)), StrokeKind::Inside);
        let text = tr(&light.text);
        let wide = p.layout_no_wrap(text.to_string(), font.clone(), ink).size().x;
        let size = (font.size * ((cell.width() - 4.0) / wide.max(1.0)).min(1.0)).max(8.0);
        p.with_clip_rect(cell.intersect(p.clip_rect())).text(
            cell.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(size),
            ink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(min: f32, max: f32) -> (Vec<String>, usize) {
        let (labels, noughts) = numbers(min, max);
        (labels.into_iter().map(|l| l.1).collect(), noughts)
    }

    #[test]
    fn scales_are_numbered_as_the_original_numbers_them() {
        let (rpm, noughts) = texts(0.0, 12000.0);
        assert_eq!((rpm.first().unwrap().as_str(), rpm.last().unwrap().as_str(), rpm.len(), noughts), ("0", "12", 13, 3));
        assert_eq!(texts(-40.0, 140.0).0, ["-40", "-20", "0", "20", "40", "60", "80", "100", "120", "140"]);
        assert_eq!(texts(10.0, 19.0).0.len(), 10);
        assert_eq!(texts(0.0, 300.0).0.len(), 16);
    }

    #[test]
    fn needles_ease_towards_a_new_reading() {
        assert_eq!(smooth(Some(0.0), 100.0, 0.060), 50.0);
        assert_eq!(smooth(Some(0.0), 100.0, 0.5), 100.0);
        assert_eq!(smooth(None, 100.0, 0.01), 100.0);
    }

    #[test]
    fn long_titles_and_many_lights_wrap() {
        assert_eq!(title_lines("Throttle position"), ("Throttle", Some("position")));
        assert_eq!(title_lines("Coolant temp"), ("Coolant temp", None));
        assert_eq!([light_rows(11), light_rows(14), light_rows(37)], [1, 1, 3]);
    }
}
