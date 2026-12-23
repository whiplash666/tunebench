//! Recording, saving, opening and graphing datalogs.

use crate::channels::{Ch, Sample, ALL};
use crate::lang::{tr, trf};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Shape, Stroke};
use std::path::Path;

const INTERVAL: f32 = 0.05;
const MAX_ROWS: usize = 20 * 60 * 60 * 2; // two hours

#[derive(Default, Clone)]
pub struct Log {
    /// The first two header lines: what was logged, and when.
    pub source: String,
    pub captured: String,
    pub rows: Vec<(f32, Sample)>,
    /// Row before which each mark goes.
    pub marks: Vec<usize>,
}

impl Log {
    pub fn duration(&self) -> f32 {
        match (self.rows.first(), self.rows.last()) {
            (Some(a), Some(b)) => b.0 - a.0,
            _ => 0.0,
        }
    }

    /// Tab separated text: the engine computer's signature, the capture date,
    /// column names, units, then the rows.
    pub fn to_msl(&self) -> String {
        let mut out = format!("\"{}\"\n\"Capture Date: {}\"\nTime", self.source, self.captured);
        for c in ALL {
            out.push('\t');
            out.push_str(c.spec().short);
        }
        out.push_str("\ns");
        for c in ALL {
            out.push('\t');
            out.push_str(c.spec().units);
        }
        out.push('\n');
        let mut marks = self.marks.iter().enumerate().peekable();
        for (i, (t, s)) in self.rows.iter().enumerate() {
            while let Some((n, _)) = marks.next_if(|m| *m.1 <= i) {
                out.push_str(&crate::trigger::mark(n, &self.captured));
            }
            out.push_str(&format!("{t:.3}"));
            for c in ALL {
                out.push_str(&format!("\t{:.3}", s.get(c)));
            }
            out.push('\n');
        }
        for (n, _) in marks {
            out.push_str(&crate::trigger::mark(n, &self.captured));
        }
        out
    }

    pub fn from_msl(text: &str) -> Result<Log, String> {
        let quoted = |l: Option<&str>| l.and_then(|l| l.strip_prefix('"')?.strip_suffix('"')).unwrap_or("").to_string();
        let source = quoted(text.lines().next());
        let captured = quoted(text.lines().nth(1)).trim_start_matches("Capture Date: ").to_string();
        let mut lines = text.lines();
        let header = lines
            .by_ref()
            .find(|l| l.split('\t').next().is_some_and(|f| f.trim().eq_ignore_ascii_case("time")))
            .ok_or_else(|| tr("This file has no column named Time, so it is not a log I can read."))?;
        let columns: Vec<Option<Ch>> = header
            .split('\t')
            .map(|name| ALL.into_iter().find(|c| c.spec().short.eq_ignore_ascii_case(name.trim())))
            .collect();
        let mut log = Log { source, captured, ..Log::default() };
        for line in lines {
            let mut fields = line.split('\t');
            let Some(Ok(t)) = fields.next().map(|f| f.trim().parse::<f32>()) else { continue };
            let mut s = Sample::default();
            for (field, col) in fields.zip(columns.iter().skip(1)) {
                if let (Some(c), Ok(v)) = (col, field.trim().parse::<f32>()) {
                    if v.is_finite() {
                        s.set(*c, v);
                    } else {
                        s.set(*c, f32::NAN);
                    }
                }
            }
            if t.is_finite() && log.rows.last().is_none_or(|l| t >= l.0) {
                log.rows.push((t, s));
            }
        }
        if log.rows.is_empty() {
            Err(tr("The log has no data rows.").into())
        } else {
            Ok(log)
        }
    }

    pub fn load(path: &Path) -> Result<Log, String> {
        let text = crate::ecudef::read_text(path).map_err(|e| trf("Could not open the file: {}", &[&e]))?;
        Log::from_msl(&text)
    }
}

#[derive(Default)]
pub struct Recorder {
    pub active: bool,
    pub log: Log,
    pub unsaved: bool,
    clock: f32,
    since: f32,
}

impl Recorder {
    pub fn start(&mut self, source: &str) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.log = Log { source: source.to_string(), captured: crate::msq::date_text(now), ..Log::default() };
        self.clock = 0.0;
        self.since = INTERVAL;
        self.active = true;
    }

    /// Seconds since this recording began.
    pub fn clock(&self) -> f32 {
        self.clock
    }

    pub fn stop(&mut self) {
        self.active = false;
    }

    pub fn step(&mut self, dt: f32, s: &Sample) {
        if !self.active {
            return;
        }
        self.clock += dt;
        self.since += dt;
        if self.since >= INTERVAL - 1e-4 {
            self.since = 0.0;
            self.log.rows.push((self.clock, *s));
            self.unsaved = true;
            if self.log.rows.len() >= MAX_ROWS {
                self.active = false;
            }
        }
    }
}

const TRACE_COLOURS: [Color32; 6] = [
    Color32::from_rgb(255, 140, 60),
    Color32::from_rgb(90, 190, 255),
    Color32::from_rgb(120, 220, 120),
    Color32::from_rgb(240, 220, 90),
    Color32::from_rgb(220, 130, 240),
    Color32::from_rgb(255, 100, 120),
];

pub struct Viewer {
    pub shown: Vec<Ch>,
    /// Seconds visible across the graph.
    pub window: f32,
    /// Time at the right edge; None follows the end of the log.
    pub right: Option<f32>,
    cursor: Option<f32>,
}

impl Default for Viewer {
    fn default() -> Self {
        Viewer { shown: vec![Ch::Rpm, Ch::Map, Ch::Tps, Ch::Afr], window: 30.0, right: None, cursor: None }
    }
}

impl Viewer {
    pub fn reset_view(&mut self) {
        self.right = None;
        self.cursor = None;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, log: &Log) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Show:"));
            for c in ALL {
                let mut on = self.shown.contains(&c);
                if ui.toggle_value(&mut on, tr(c.spec().short)).changed() {
                    if on && self.shown.len() < TRACE_COLOURS.len() {
                        self.shown.push(c);
                    } else {
                        self.shown.retain(|x| *x != c);
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr("Time across:"));
            ui.add(egui::Slider::new(&mut self.window, 5.0..=600.0).logarithmic(true).suffix(" s"));
            if ui.button(tr("Whole log")).clicked() {
                self.window = log.duration().max(5.0);
                self.right = None;
            }
            if ui.button(tr("Jump to end")).clicked() {
                self.right = None;
            }
            ui.weak(tr("Drag to move back and forth · scroll to zoom"));
        });

        let (resp, p) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        p.rect_filled(rect, 6.0, Color32::from_rgb(14, 16, 21));
        if log.rows.is_empty() {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                tr("No data yet. Press “Start log” to record, or open a saved log."),
                FontId::proportional(16.0),
                Color32::from_gray(160),
            );
            return;
        }
        if self.shown.is_empty() {
            return;
        }

        let first = log.rows[0].0;
        let last = log.rows[log.rows.len() - 1].0;
        let plot = rect.shrink(8.0);
        let min_right = (first + self.window).min(last);
        let mut right = self.right.unwrap_or(last).clamp(min_right, last);
        if resp.dragged() {
            right = (right - resp.drag_delta().x / plot.width() * self.window).clamp(min_right, last);
            self.right = (right < last - 0.01).then_some(right);
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            self.window = (self.window * (1.0 - scroll * 0.003)).clamp(5.0, 600.0);
        }
        let left = right - self.window;
        let x_of = |t: f32| plot.left() + (t - left) / self.window * plot.width();
        if let Some(pos) = resp.hover_pos() {
            self.cursor = Some(left + (pos.x - plot.left()) / plot.width() * self.window);
        }

        let start = log.rows.partition_point(|r| r.0 < left);
        let end = log.rows.partition_point(|r| r.0 <= right);
        let visible = &log.rows[start..end];
        let stride = (visible.len() / (plot.width() as usize).max(1)).max(1);

        let at = self.cursor.unwrap_or(last).clamp(first, last);
        let cursor_row = log.rows.partition_point(|r| r.0 < at).min(log.rows.len() - 1);
        let strip_h = plot.height() / self.shown.len() as f32;
        for (i, ch) in self.shown.iter().enumerate() {
            let spec = ch.spec();
            let strip = Rect::from_min_size(pos2(plot.left(), plot.top() + i as f32 * strip_h), vec2(plot.width(), strip_h));
            let inner = strip.shrink2(vec2(0.0, 6.0));
            p.line_segment([strip.left_bottom(), strip.right_bottom()], Stroke::new(1.0, Color32::from_gray(48)));
            let colour = TRACE_COLOURS[i % TRACE_COLOURS.len()];
            let pts = visible
                .iter()
                .step_by(stride)
                .filter(|(_, s)| s.get(*ch).is_finite())
                .map(|(t, s)| {
                    let v = ((s.get(*ch) - spec.min) / (spec.max - spec.min)).clamp(0.0, 1.0);
                    pos2(x_of(*t), inner.bottom() - v * inner.height())
                })
                .collect();
            p.add(Shape::line(pts, Stroke::new(1.5, colour)));
            let value = log.rows[cursor_row].1.get(*ch);
            p.text(
                strip.left_top() + vec2(4.0, 4.0),
                Align2::LEFT_TOP,
                format!("{}  {:.*} {}", tr(spec.name), spec.decimals, value, tr(spec.units)),
                FontId::proportional(13.0),
                colour,
            );
            p.text(
                strip.right_top() + vec2(-4.0, 4.0),
                Align2::RIGHT_TOP,
                trf("{} to {}", &[&spec.min, &spec.max]),
                FontId::proportional(10.5),
                Color32::from_gray(110),
            );
        }
        if at >= left && at <= right {
            let x = x_of(at);
            p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], Stroke::new(1.0, Color32::from_gray(200)));
            p.text(
                pos2(x + 4.0, plot.bottom()),
                Align2::LEFT_BOTTOM,
                format!("{:.2} s", at - first),
                FontId::monospace(11.0),
                Color32::WHITE,
            );
        }
    }
}
