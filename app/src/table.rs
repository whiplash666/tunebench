//! The spreadsheet-like editor used for every two-dimensional table.

use crate::tune::{axis_pos, Table};
use crate::lang::{tr, trf};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Event, FontId, Key, Modifiers, Painter, Pos2, Rect, Sense, Stroke, StrokeKind,
};

/// How a table's cells are shown and edited.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spec {
    pub lo: f32,
    pub hi: f32,
    pub step: f32,
    pub decimals: usize,
}

/// An axis number with only as many decimals as it needs.
pub fn axis_number(v: f32) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{v:.0}")
    } else if (v * 10.0 - (v * 10.0).round()).abs() < 0.05 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

const LOW: [f32; 3] = [0., 113., 224.];
const MIDDLE: [f32; 3] = [204., 255., 255.];
const HIGH: [f32; 3] = [0., 255., 255.];

/// A cell's colour: a straight blend from the table's lowest value through the
/// halfway point to its highest. A table that is all one number stays white.
pub fn colour(v: f32, lo: f32, hi: f32) -> Color32 {
    if hi - lo <= 0.0 {
        return Color32::WHITE;
    }
    let mid = (lo + hi) / 2.0;
    let (a, b, f) = if v <= mid { (LOW, MIDDLE, (v - lo) / (mid - lo)) } else { (MIDDLE, HIGH, (v - mid) / (hi - mid)) };
    let f = f.clamp(0.0, 1.0);
    let m = |k: usize| (a[k] + (b[k] - a[k]) * f) as u8;
    Color32::from_rgb(m(0), m(1), m(2))
}

/// White lettering on dark cells, black on the rest.
pub fn ink(back: Color32) -> Color32 {
    let (r, g, b) = (back.r() as u32, back.g() as u32, back.b() as u32);
    if r + g + b <= 320 && r.max(g).max(b) <= 179 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

pub struct GridLayout {
    pub cells: Rect,
    pub cw: f32,
    pub ch: f32,
    ny: usize,
}

impl GridLayout {
    pub fn cell(&self, col: usize, row: usize) -> Rect {
        let min = pos2(
            self.cells.left() + col as f32 * self.cw,
            self.cells.top() + (self.ny - 1 - row) as f32 * self.ch,
        );
        Rect::from_min_size(min, vec2(self.cw, self.ch))
    }

    pub fn hit(&self, p: Pos2, nx: usize) -> (usize, usize) {
        let col = ((p.x - self.cells.left()) / self.cw).floor().clamp(0.0, nx as f32 - 1.0) as usize;
        let from_top = ((p.y - self.cells.top()) / self.ch).floor().clamp(0.0, self.ny as f32 - 1.0) as usize;
        (col, self.ny - 1 - from_top)
    }

    /// Screen position of an operating point, between cell centres.
    pub fn point(&self, t: &Table, rpm: f32, load: f32) -> Pos2 {
        let (c, fx) = axis_pos(&t.x, rpm);
        let (r, fy) = axis_pos(&t.y, load);
        let a = self.cell(c, r).center();
        pos2(a.x + fx * self.cw, a.y - fy * self.ch)
    }
}

/// Draw the grid with its two axes. `colour` and `text` describe each cell.
pub fn draw_grid(
    p: &Painter,
    area: Rect,
    t: &Table,
    names: (&str, &str),
    colour: impl Fn(usize, usize) -> Color32,
    text: impl Fn(usize, usize) -> String,
) -> GridLayout {
    let axis_w = 46.0;
    let axis_h = 34.0;
    let cells = Rect::from_min_max(pos2(area.left() + axis_w, area.top()), pos2(area.right(), area.bottom() - axis_h));
    let g = GridLayout { cells, cw: cells.width() / t.nx() as f32, ch: cells.height() / t.ny() as f32, ny: t.ny() };
    let font = FontId::monospace((g.cw * 0.30).min(g.ch * 0.55).clamp(8.0, 14.0));
    for row in 0..t.ny() {
        for col in 0..t.nx() {
            let r = g.cell(col, row);
            let back = colour(col, row);
            p.rect_filled(r.shrink(0.5), 0.0, back);
            p.text(r.center(), Align2::CENTER_CENTER, text(col, row), font.clone(), ink(back));
        }
        let y = g.cell(0, row).center().y;
        p.text(
            pos2(cells.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            axis_number(t.y[row]),
            font.clone(),
            Color32::from_gray(200),
        );
    }
    // Narrow grids have no room for every number.
    let every = if g.cw < 30.0 { 3 } else { 1 };
    for col in (0..t.nx()).step_by(every) {
        p.text(
            pos2(g.cell(col, 0).center().x, cells.bottom() + 9.0),
            Align2::CENTER_CENTER,
            axis_number(t.x[col]),
            font.clone(),
            Color32::from_gray(200),
        );
    }
    let label = FontId::proportional(11.5);
    p.text(
        pos2(cells.center().x, cells.bottom() + 25.0),
        Align2::CENTER_CENTER,
        tr(names.0),
        label.clone(),
        Color32::from_gray(140),
    );
    p.text(
        pos2(area.left(), cells.bottom() + 25.0),
        Align2::LEFT_CENTER,
        tr(names.1),
        label,
        Color32::from_gray(140),
    );
    g
}

/// A question the editor is waiting to have answered.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Set,
    Add,
    Subtract,
    Scale,
    SmoothingFactor,
}

impl Ask {
    fn question(self) -> &'static str {
        match self {
            Ask::Set => "Set selected cells to:",
            Ask::Add => "Increase selected cells by:",
            Ask::Subtract => "Decrease selected cells by:",
            Ask::Scale => "Multiply selected cells by (1.2 = raise by 20 %):",
            Ask::SmoothingFactor => "Smoothing factor, 0.0 to 1.0 (higher smooths more):",
        }
    }
}

/// Steps taken at once with Ctrl held.
const BIG_STEP: f32 = 5.0;
/// Share changed by Shift with the up and down keys.
const PERCENT_STEP: f32 = 0.05;

pub struct Editor {
    pub spec: Spec,
    pub cursor: (usize, usize),
    pub anchor: (usize, usize),
    entry: String,
    /// The number being typed has already changed the table.
    typed_in: bool,
    smoothing: f32,
    ask: Option<(Ask, String)>,
    undo: Vec<Vec<f32>>,
    redo: Vec<Vec<f32>>,
    dragging: bool,
}

#[derive(Clone, Copy)]
pub enum Op {
    Set(f32),
    Add(f32),
    Scale(f32),
    /// Blend between the selection's four corners.
    Interpolate,
    /// Blend each row between its first and last selected cell.
    Across,
    /// Blend each column between its first and last selected cell.
    Down,
    Smooth,
    /// Copy the top left selected cell upwards and to the right.
    Fill,
}

impl Editor {
    pub fn new(spec: Spec) -> Self {
        Editor {
            spec,
            cursor: (5, 5),
            anchor: (5, 5),
            entry: String::new(),
            typed_in: false,
            smoothing: 0.7,
            ask: None,
            undo: vec![],
            redo: vec![],
            dragging: false,
        }
    }

    /// Keep the selection inside a table that may be smaller than the last one.
    fn clamp_to(&mut self, t: &Table) {
        let (x, y) = (t.nx() - 1, t.ny() - 1);
        self.cursor = (self.cursor.0.min(x), self.cursor.1.min(y));
        self.anchor = (self.anchor.0.min(x), self.anchor.1.min(y));
    }

    pub fn forget_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.clear_entry();
        self.ask = None;
    }

    fn clear_entry(&mut self) {
        self.entry.clear();
        self.typed_in = false;
    }

    /// Selected columns and rows, inclusive.
    pub fn selection(&self) -> (usize, usize, usize, usize) {
        (
            self.cursor.0.min(self.anchor.0),
            self.cursor.0.max(self.anchor.0),
            self.cursor.1.min(self.anchor.1),
            self.cursor.1.max(self.anchor.1),
        )
    }

    fn many_selected(&self) -> bool {
        self.cursor != self.anchor
    }

    pub fn remember(&mut self, t: &Table) {
        self.undo.push(t.z.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self, t: &mut Table) {
        self.clear_entry();
        if let Some(z) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut t.z, z));
        }
    }

    pub fn redo(&mut self, t: &mut Table) {
        self.clear_entry();
        if let Some(z) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut t.z, z));
        }
    }

    pub fn apply(&mut self, t: &mut Table, op: Op) {
        self.clear_entry();
        let before = t.clone();
        self.change(t, op);
        if t.z != before.z {
            self.remember(&before);
        }
    }

    /// Do an edit without recording it for undo.
    fn change(&mut self, t: &mut Table, op: Op) {
        self.clamp_to(t);
        let (c0, c1, r0, r1) = self.selection();
        let (lo, hi) = (self.spec.lo, self.spec.hi);
        // Fraction of the way along an axis, by position when its numbers repeat.
        let along = |axis: &[f32], a: usize, b: usize, i: usize| {
            if a == b {
                0.0
            } else if axis[b] != axis[a] {
                (axis[i] - axis[a]) / (axis[b] - axis[a])
            } else {
                (i - a) as f32 / (b - a) as f32
            }
        };
        let before = t.clone();
        // Filling reaches past the selection, to the top and right edges.
        let (last_col, last_row) = match op {
            Op::Fill => (t.nx() - 1, t.ny() - 1),
            _ => (c1, r1),
        };
        for r in r0..=last_row {
            for c in c0..=last_col {
                let v = before.get(c, r);
                let new = match op {
                    Op::Set(x) => x,
                    Op::Add(d) => (((v + d) as f64 * 1e4).round() / 1e4) as f32,
                    Op::Scale(by) => v * by,
                    Op::Fill => before.get(c0, r1),
                    Op::Across => {
                        let f = along(&t.x, c0, c1, c);
                        before.get(c0, r) * (1.0 - f) + before.get(c1, r) * f
                    }
                    Op::Down => {
                        let f = along(&t.y, r0, r1, r);
                        before.get(c, r0) * (1.0 - f) + before.get(c, r1) * f
                    }
                    Op::Interpolate => {
                        let fx = along(&t.x, c0, c1, c);
                        let fy = along(&t.y, r0, r1, r);
                        let low = before.get(c0, r0) * (1.0 - fx) + before.get(c1, r0) * fx;
                        let high = before.get(c0, r1) * (1.0 - fx) + before.get(c1, r1) * fx;
                        low * (1.0 - fy) + high * fy
                    }
                    Op::Smooth => {
                        // The cell keeps 1 - factor of itself and takes an eighth
                        // of the factor from each neighbour. Off the edge of the
                        // table, the cell stands in for the missing neighbour.
                        let mut sum = (1.0 - self.smoothing) * v;
                        let share = self.smoothing / 8.0;
                        for dr in -1i32..=1 {
                            for dc in -1i32..=1 {
                                if (dc, dr) == (0, 0) {
                                    continue;
                                }
                                let (cc, rr) = (c as i32 + dc, r as i32 + dr);
                                let inside = cc >= 0 && rr >= 0 && (cc as usize) < t.nx() && (rr as usize) < t.ny();
                                sum += share * if inside { before.get(cc as usize, rr as usize) } else { v };
                            }
                        }
                        sum
                    }
                };
                t.set(c, r, new.clamp(lo, hi));
            }
        }
    }

    pub fn copy_text(&self, t: &Table) -> String {
        let (c0, c1, r0, r1) = self.selection();
        let d = self.spec.decimals;
        (r0..=r1)
            .rev()
            .map(|r| (c0..=c1).map(|c| format!("{:.*}", d, t.get(c, r))).collect::<Vec<_>>().join("\t"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Paste a block of numbers with its top left at the selection's top left.
    pub fn paste(&mut self, t: &mut Table, text: &str) {
        self.clamp_to(t);
        self.clear_entry();
        let (c0, _, _, r1) = self.selection();
        let (lo, hi) = (self.spec.lo, self.spec.hi);
        let before = t.clone();
        let mut last = (c0, r1);
        for (dr, line) in text.trim().lines().enumerate() {
            if dr > r1 {
                break;
            }
            for (dc, field) in line.split(['\t', ';', ' ']).filter(|f| !f.is_empty()).enumerate() {
                if let Ok(v) = field.trim().parse::<f32>() {
                    if c0 + dc < t.nx() && v.is_finite() {
                        t.set(c0 + dc, r1 - dr, v.clamp(lo, hi));
                        last = (last.0.max(c0 + dc), last.1.min(r1 - dr));
                    }
                }
            }
        }
        if t.z != before.z {
            self.remember(&before);
            self.anchor = (c0, r1);
            self.cursor = last;
        }
    }

    /// A digit, point or minus sign. With several cells selected the number goes
    /// into them as it is typed; a single cell waits for Enter.
    fn type_char(&mut self, t: &mut Table, ch: char) {
        self.entry.push(ch);
        self.apply_typed(t);
    }

    fn apply_typed(&mut self, t: &mut Table) {
        if !self.many_selected() {
            return;
        }
        let Ok(v) = self.entry.parse::<f32>() else { return };
        if !self.typed_in {
            self.remember(t);
            self.typed_in = true;
        }
        self.change(t, Op::Set(v));
    }

    fn open_question(&mut self, ask: Ask) {
        self.clear_entry();
        let start = match ask {
            Ask::SmoothingFactor => format!("{}", self.smoothing),
            _ => String::new(),
        };
        self.ask = Some((ask, start));
    }

    fn step_by(&mut self, t: &mut Table, steps: f32) {
        self.apply(t, Op::Add(self.spec.step * steps));
    }

    fn keyboard(&mut self, ui: &egui::Ui, t: &mut Table) {
        let events = ui.input(|i| i.events.clone());
        for e in events {
            match e {
                Event::Text(s) => {
                    for ch in s.chars() {
                        match ch {
                            '0'..='9' => self.type_char(t, ch),
                            '.' if !self.entry.is_empty() && !self.entry.contains('.') => self.type_char(t, ch),
                            '-' if self.spec.lo < 0.0 && self.entry.is_empty() && !self.many_selected() => {
                                self.type_char(t, ch)
                            }
                            '.' | 'q' => self.step_by(t, 1.0),
                            ',' | 'w' => self.step_by(t, -1.0),
                            '>' | 'Q' => self.apply(t, Op::Scale(1.0 + PERCENT_STEP)),
                            '<' | 'W' => self.apply(t, Op::Scale(1.0 - PERCENT_STEP)),
                            '=' => self.open_question(Ask::Set),
                            '+' => self.open_question(Ask::Add),
                            '-' if self.many_selected() => self.open_question(Ask::Subtract),
                            '*' => self.open_question(Ask::Scale),
                            '/' => self.apply(t, Op::Interpolate),
                            'h' => self.apply(t, Op::Across),
                            'v' => self.apply(t, Op::Down),
                            's' => self.apply(t, Op::Smooth),
                            'f' => self.apply(t, Op::Fill),
                            _ => {}
                        }
                        // The rest of this keypress belongs to the question.
                        if self.ask.is_some() {
                            break;
                        }
                    }
                }
                Event::Copy | Event::Cut => ui.ctx().copy_text(self.copy_text(t)),
                Event::Paste(s) => self.paste(t, &s),
                Event::Key { key, pressed: true, modifiers, .. } => self.key(key, modifiers, t),
                _ => {}
            }
        }
        // Keep the arrow keys and Tab for the table rather than moving focus around.
        ui.input_mut(|i| {
            for key in [Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::Tab] {
                i.consume_key(Modifiers::NONE, key);
                i.consume_key(Modifiers::SHIFT, key);
            }
        });
    }

    fn key(&mut self, key: Key, m: Modifiers, t: &mut Table) {
        let (mut c, mut r) = self.cursor;
        match key {
            Key::ArrowLeft => c = c.saturating_sub(1),
            Key::ArrowRight => c = (c + 1).min(t.nx() - 1),
            Key::ArrowUp => r = (r + 1).min(t.ny() - 1),
            Key::ArrowDown => r = r.saturating_sub(1),
            Key::Enter => {
                match self.entry.parse::<f32>() {
                    Ok(v) if !self.typed_in => self.apply(t, Op::Set(v)),
                    _ => self.clear_entry(),
                }
                return;
            }
            Key::Escape => {
                if self.typed_in {
                    self.undo(t);
                    self.redo.pop();
                }
                self.clear_entry();
                return;
            }
            Key::Backspace => {
                self.entry.pop();
                self.apply_typed(t);
                return;
            }
            Key::Period if m.command => return self.step_by(t, BIG_STEP),
            Key::Comma if m.command => return self.step_by(t, -BIG_STEP),
            Key::F if m.command => return self.apply(t, Op::Fill),
            Key::Z if m.command && m.shift => return self.redo(t),
            Key::Z if m.command => return self.undo(t),
            Key::Y if m.command => return self.redo(t),
            Key::A if m.command => {
                self.clear_entry();
                self.anchor = (0, 0);
                self.cursor = (t.nx() - 1, t.ny() - 1);
                return;
            }
            _ => return,
        }
        self.clear_entry();
        self.cursor = (c, r);
        if !m.shift {
            self.anchor = self.cursor;
        }
    }

    /// The small window that asks for a number.
    fn question(&mut self, ctx: &egui::Context, t: &mut Table) {
        let Some((ask, mut text)) = self.ask.take() else { return };
        let mut done = false;
        let mut cancel = false;
        egui::Window::new(tr("Table"))
            .id(egui::Id::unique("table question"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(tr(ask.question()));
                let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(120.0));
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    done = true;
                } else {
                    field.request_focus();
                }
                ui.horizontal(|ui| {
                    done |= ui.button(tr("OK")).clicked();
                    cancel = ui.button(tr("Cancel")).clicked();
                });
            });
        cancel |= ctx.input(|i| i.key_pressed(Key::Escape));
        if cancel {
            return;
        }
        if !done {
            self.ask = Some((ask, text));
            return;
        }
        let Ok(v) = text.trim().parse::<f32>() else { return };
        if !v.is_finite() {
            return;
        }
        match ask {
            Ask::Set => self.apply(t, Op::Set(v)),
            Ask::Add => self.apply(t, Op::Add(v)),
            Ask::Subtract => self.apply(t, Op::Add(-v)),
            Ask::Scale => self.apply(t, Op::Scale(v)),
            Ask::SmoothingFactor => self.smoothing = v.clamp(0.0, 1.0),
        }
    }

    /// The buttons above the table.
    pub fn toolbar(&mut self, ui: &mut egui::Ui, t: &mut Table) {
        ui.horizontal_wrapped(|ui| {
            let step = self.spec.step;
            if ui.button(tr("Set to  =")).clicked() {
                self.open_question(Ask::Set);
            }
            if ui.button(tr("Add  +")).clicked() {
                self.open_question(Ask::Add);
            }
            if ui.button(tr("Subtract  −")).clicked() {
                self.open_question(Ask::Subtract);
            }
            if ui.button(tr("Scale  ×")).on_hover_text(tr("1.05 means 5 % more")).clicked() {
                self.open_question(Ask::Scale);
            }
            ui.separator();
            let keys = tr("Keys: , and . step once, with Ctrl five times; Shift changes by 5 %");
            if ui.button(format!("− {step}")).on_hover_text(keys).clicked() {
                self.step_by(t, -1.0);
            }
            if ui.button(format!("+ {step}")).on_hover_text(keys).clicked() {
                self.step_by(t, 1.0);
            }
            ui.separator();
            if ui.button(tr("Interpolate  /")).on_hover_text(tr("Blend between the four corners")).clicked() {
                self.apply(t, Op::Interpolate);
            }
            if ui.button(tr("Across  H")).on_hover_text(tr("Blend each row between its two ends")).clicked() {
                self.apply(t, Op::Across);
            }
            if ui.button(tr("Down  V")).on_hover_text(tr("Blend each column between its two ends")).clicked() {
                self.apply(t, Op::Down);
            }
            let smooth = ui.button(tr("Smooth  S")).on_hover_text(tr("Soften steps. Right-click to set how strongly"));
            if smooth.clicked() {
                self.apply(t, Op::Smooth);
            }
            if smooth.secondary_clicked() {
                self.open_question(Ask::SmoothingFactor);
            }
            if ui.button(tr("Fill  F")).on_hover_text(tr("Copy the top left cell up and to the right")).clicked() {
                self.apply(t, Op::Fill);
            }
            ui.separator();
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tr("Undo"))).clicked() {
                self.undo(t);
            }
            if ui.add_enabled(!self.redo.is_empty(), egui::Button::new(tr("Redo"))).clicked() {
                self.redo(t);
            }
            if !self.entry.is_empty() && !self.typed_in {
                ui.colored_label(Color32::YELLOW, trf("typing {}  (Enter to apply)", &[&self.entry]));
            }
        });
        self.question(ui.ctx(), t);
    }

    /// The grid itself. `live` is the engine's current (rpm, load).
    pub fn grid(&mut self, ui: &mut egui::Ui, t: &mut Table, names: (&str, &str), live: Option<(f32, f32)>, keys: bool) {
        self.clamp_to(t);
        if keys && self.ask.is_none() && ui.ctx().memory(|m| m.focused().is_none()) {
            self.keyboard(ui, t);
        }
        let (resp, p) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let (lo, hi) = t.range();
        let d = self.spec.decimals;
        let g = draw_grid(
            &p,
            resp.rect,
            t,
            names,
            |c, r| colour(t.get(c, r), lo, hi),
            |c, r| format!("{:.*}", d, t.get(c, r)),
        );

        if let Some(pos) = resp.interact_pointer_pos() {
            if resp.is_pointer_button_down_on() && g.cells.expand(2.0).contains(pos) && !self.dragging {
                let cell = g.hit(pos, t.nx());
                self.cursor = cell;
                if !ui.input(|i| i.modifiers.shift) {
                    self.anchor = cell;
                }
                self.dragging = true;
                self.clear_entry();
                ui.ctx().memory_mut(|m| {
                    if let Some(f) = m.focused() {
                        m.surrender_focus(f);
                    }
                });
            } else if self.dragging {
                self.cursor = g.hit(pos, t.nx());
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dragging = false;
        }

        let (c0, c1, r0, r1) = self.selection();
        let sel = g.cell(c0, r1).union(g.cell(c1, r0));
        p.rect_filled(sel, 0.0, Color32::from_rgba_unmultiplied(120, 60, 160, 55));
        p.rect_stroke(sel, 0.0, Stroke::new(3.0, Color32::BLACK), StrokeKind::Inside);
        p.rect_stroke(sel.shrink(3.0), 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
        p.rect_stroke(g.cell(self.cursor.0, self.cursor.1).shrink(2.5), 0.0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);

        if let Some((rpm, load)) = live {
            let pt = g.point(t, rpm, load);
            let line = Stroke::new(1.0, Color32::from_rgba_unmultiplied(20, 20, 20, 150));
            p.line_segment([pos2(g.cells.left(), pt.y), pos2(g.cells.right(), pt.y)], line);
            p.line_segment([pos2(pt.x, g.cells.top()), pos2(pt.x, g.cells.bottom())], line);
            p.circle_filled(pt, 7.0, Color32::from_rgba_unmultiplied(255, 255, 255, 200));
            p.circle_stroke(pt, 7.0, Stroke::new(2.0, Color32::BLACK));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> (Editor, Table) {
        let mut e = Editor::new(Spec { lo: 0.0, hi: 200.0, step: 1.0, decimals: 0 });
        (e.anchor, e.cursor) = ((0, 0), (2, 2));
        let t = Table { x: vec![0., 1., 4.], y: vec![0., 3., 4.], z: vec![10., 20., 30., 40., 100., 60., 70., 80., 90.] };
        (e, t)
    }

    #[test]
    fn smoothing_takes_an_eighth_of_the_factor_from_each_neighbour() {
        let (mut e, mut t) = editor();
        e.apply(&mut t, Op::Smooth);
        // Middle: 0.3 * 100 + 0.7 / 8 * 400.
        assert!((t.get(1, 1) - 65.0).abs() < 1e-3);
        // Corner: five neighbours are off the table and count as itself.
        assert!((t.get(0, 0) - (0.3 * 10. + 0.0875 * (5. * 10. + 20. + 40. + 100.))).abs() < 1e-3);
    }

    #[test]
    fn blending_follows_the_axis_numbers() {
        let (mut e, mut t) = editor();
        e.apply(&mut t, Op::Across);
        assert_eq!(t.get(1, 0), 15.0);
        e.apply(&mut t, Op::Down);
        assert_eq!(t.get(0, 1), 55.0);
    }

    #[test]
    fn fill_reaches_up_and_to_the_right() {
        let (mut e, mut t) = editor();
        (e.anchor, e.cursor) = ((1, 1), (1, 1));
        e.apply(&mut t, Op::Fill);
        assert_eq!(t.z, [10., 20., 30., 40., 100., 100., 70., 100., 100.]);
    }

    #[test]
    fn typing_over_several_cells_applies_at_once_as_one_edit() {
        let (mut e, mut t) = editor();
        e.type_char(&mut t, '5');
        e.type_char(&mut t, '5');
        assert!(t.z.iter().all(|v| *v == 55.0));
        e.undo(&mut t);
        assert_eq!(t.get(1, 1), 100.0);
    }

    #[test]
    fn colours_run_from_the_lowest_through_the_middle_to_the_highest() {
        assert_eq!(colour(0., 0., 10.), Color32::from_rgb(0, 113, 224));
        assert_eq!(colour(5., 0., 10.), Color32::from_rgb(204, 255, 255));
        assert_eq!(colour(10., 0., 10.), Color32::from_rgb(0, 255, 255));
        assert_eq!(colour(3., 3., 3.), Color32::WHITE);
    }
}
