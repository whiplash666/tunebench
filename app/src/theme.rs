//! The classic dark look: black and charcoal with ivory lettering and brass
//! accents, bevelled menu buttons with drawn icons, and the tabs.

use crate::lang::tr;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Painter, PopupCloseBehavior, Pos2, Rect, Response, Sense,
    Shape, Stroke, StrokeKind,
};
use std::f32::consts::TAU;

pub const PANEL: Color32 = Color32::from_rgb(22, 22, 23);
pub const TEXT: Color32 = Color32::from_rgb(226, 220, 204);
/// Behind the gauges.
pub const DESK: Color32 = Color32::from_rgb(12, 12, 13);
const BUTTON: Color32 = Color32::from_rgb(38, 37, 35);
const BUTTON_HOT: Color32 = Color32::from_rgb(64, 54, 36);
const PRESSED: Color32 = Color32::from_rgb(84, 66, 34);
const EDGE: Color32 = Color32::from_rgb(78, 72, 60);
const ACCENT: Color32 = Color32::from_rgb(196, 160, 92);
const WARM: Color32 = Color32::from_rgb(208, 112, 52);
const BUTTON_HEIGHT: f32 = 30.0;

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = vec2(8.0, 4.0);
        s.spacing.item_spacing = vec2(7.0, 5.0);
        s.visuals.panel_fill = PANEL;
        s.visuals.window_fill = Color32::from_rgb(30, 29, 28);
        s.visuals.window_stroke.color = EDGE;
        s.visuals.extreme_bg_color = Color32::from_rgb(12, 12, 13);
        s.visuals.selection.bg_fill = PRESSED;
        s.visuals.selection.stroke.color = TEXT;
        s.visuals.hyperlink_color = ACCENT;
        s.visuals.widgets.inactive.weak_bg_fill = BUTTON;
        s.visuals.widgets.inactive.bg_fill = Color32::from_rgb(48, 46, 42);
        s.visuals.widgets.hovered.weak_bg_fill = BUTTON_HOT;
        s.visuals.widgets.hovered.bg_fill = BUTTON_HOT;
        s.visuals.widgets.hovered.bg_stroke.color = ACCENT;
        s.visuals.widgets.active.weak_bg_fill = PRESSED;
        s.visuals.widgets.active.bg_fill = PRESSED;
        s.visuals.widgets.open.weak_bg_fill = BUTTON_HOT;
        // Menu and label text bright enough to read at a glance.
        s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(188, 182, 168);
        s.visuals.widgets.inactive.fg_stroke.color = TEXT;
    });
}

/// Give the buttons of a window the border and fill of the menu buttons.
pub fn outline_buttons(ui: &mut egui::Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill = BUTTON;
    widgets.inactive.bg_stroke = Stroke::new(1.0, EDGE);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Gear,
    Injector,
    Plug,
    Wrench,
    Idle,
    Gears,
    Probe,
    Network,
    Board,
    Lens,
}

impl Icon {
    /// The picture that suits a menu of this name.
    pub fn for_menu(title: &str) -> Icon {
        let t = title.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
        if has(&["fuel"]) {
            Icon::Injector
        } else if has(&["ignition", "spark"]) {
            Icon::Plug
        } else if has(&["crank", "start"]) {
            Icon::Wrench
        } else if has(&["idle", "warm"]) {
            Icon::Idle
        } else if has(&["advanced", "boost", "accel"]) {
            Icon::Gears
        } else if has(&["sensor"]) {
            Icon::Probe
        } else if has(&["can", "comm"]) {
            Icon::Network
        } else if has(&["controller", "tool"]) {
            Icon::Board
        } else if has(&["view", "table", "map", "tune"]) {
            Icon::Lens
        } else {
            Icon::Gear
        }
    }
}

fn gear(p: &Painter, c: Pos2, r: f32, colour: Color32) {
    p.circle_stroke(c, r * 0.62, Stroke::new(r * 0.36, colour));
    for i in 0..8 {
        let a = TAU * i as f32 / 8.0;
        let dir = vec2(a.cos(), a.sin());
        p.line_segment([c + dir * r * 0.7, c + dir * r], Stroke::new(r * 0.32, colour));
    }
}

/// Draw an icon inside a square of side `2 r` around `c`.
fn icon(p: &Painter, c: Pos2, r: f32, which: Icon) {
    let at = |x: f32, y: f32| pos2(c.x + x * r, c.y + y * r);
    let line = |a: Pos2, b: Pos2, w: f32, colour: Color32| {
        p.line_segment([a, b], Stroke::new(w * r, colour));
    };
    let pale = Color32::from_rgb(182, 176, 160);
    match which {
        Icon::Gear => gear(p, c, r, pale),
        Icon::Gears => {
            gear(p, at(-0.35, 0.2), r * 0.7, pale);
            gear(p, at(0.55, -0.4), r * 0.5, ACCENT);
        }
        Icon::Injector => {
            line(at(-0.9, 0.9), at(-0.3, 0.3), 0.18, pale);
            line(at(-0.3, 0.3), at(0.45, -0.45), 0.55, WARM);
            line(at(0.45, -0.45), at(0.9, -0.9), 0.3, pale);
        }
        Icon::Plug => {
            line(at(-0.9, 0.9), at(-0.5, 0.5), 0.14, WARM);
            line(at(-0.5, 0.5), at(-0.1, 0.1), 0.42, pale);
            line(at(-0.1, 0.1), at(0.5, -0.5), 0.56, ACCENT);
            line(at(0.5, -0.5), at(0.9, -0.9), 0.24, pale);
        }
        Icon::Wrench => {
            line(at(-0.75, 0.75), at(0.25, -0.25), 0.3, pale);
            p.circle_stroke(at(0.45, -0.45), r * 0.36, Stroke::new(r * 0.24, pale));
            line(at(0.45, -0.45), at(0.95, -0.95), 0.3, PANEL);
        }
        Icon::Idle => {
            p.circle_stroke(c, r * 0.85, Stroke::new(r * 0.18, pale));
            line(c, at(-0.4, -0.45), 0.18, WARM);
            p.circle_filled(c, r * 0.18, pale);
        }
        Icon::Probe => {
            line(at(-0.8, -0.8), at(0.8, 0.8), 0.22, pale);
            line(at(0.8, -0.8), at(-0.8, 0.8), 0.22, ACCENT);
            p.circle_filled(at(0.8, -0.8), r * 0.22, ACCENT);
        }
        Icon::Network => {
            line(at(0.0, -0.5), at(0.0, 0.1), 0.14, pale);
            line(at(-0.65, 0.1), at(0.65, 0.1), 0.14, pale);
            for (x, y) in [(0.0, -0.65), (-0.65, 0.55), (0.65, 0.55)] {
                p.rect_stroke(
                    Rect::from_center_size(at(x, y), vec2(r * 0.6, r * 0.45)),
                    1.0,
                    Stroke::new(r * 0.14, ACCENT),
                    StrokeKind::Middle,
                );
            }
        }
        Icon::Board => {
            let body = Rect::from_center_size(c, vec2(r * 1.8, r * 1.3));
            p.rect_filled(body, 2.0, Color32::from_rgb(92, 118, 82));
            p.rect_filled(Rect::from_center_size(at(-0.2, 0.0), vec2(r * 0.7, r * 0.6)), 1.0, PANEL);
            for x in [0.45, 0.7] {
                line(at(x, -0.4), at(x, 0.4), 0.1, pale);
            }
        }
        Icon::Lens => {
            p.circle_stroke(at(0.2, -0.2), r * 0.58, Stroke::new(r * 0.2, pale));
            line(at(-0.25, 0.25), at(-0.85, 0.85), 0.3, pale);
        }
    }
}

/// A raised face: lighter at the top, with a thin highlight and a dark edge.
fn bevel(p: &Painter, rect: Rect, fill: Color32, edge: Color32) {
    let shade = |by: i16| {
        let lift = |c: u8| (i16::from(c) + by).clamp(0, 255) as u8;
        Color32::from_rgb(lift(fill.r()), lift(fill.g()), lift(fill.b()))
    };
    let mut mesh = egui::Mesh::default();
    for (corner, colour) in [
        (rect.left_top(), shade(14)),
        (rect.right_top(), shade(14)),
        (rect.right_bottom(), shade(-10)),
        (rect.left_bottom(), shade(-10)),
    ] {
        mesh.colored_vertex(corner, colour);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
    p.line_segment([rect.left_top() + vec2(1.0, 1.5), rect.right_top() + vec2(-1.0, 1.5)], Stroke::new(1.0, shade(34)));
    p.rect_stroke(rect, 2.0, Stroke::new(1.0, edge), StrokeKind::Inside);
}

/// How wide a button needs to be to show its icon and name.
pub fn button_width(p: &Painter, label: &str) -> f32 {
    p.layout_no_wrap(tr(label).to_owned(), FontId::proportional(13.0), TEXT).size().x + 38.0
}

/// One button of the menu row.
pub fn big_button(ui: &mut egui::Ui, width: f32, which: Icon, label: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, BUTTON_HEIGHT), Sense::click());
    let hot = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let p = ui.painter();
    bevel(p, rect, if hot { BUTTON_HOT } else { BUTTON }, if hot { ACCENT } else { EDGE });
    let label = tr(label);
    let text = p.layout_no_wrap(label.to_owned(), FontId::proportional(13.0), TEXT);
    let all = text.size().x + 26.0;
    let left = rect.center().x - all / 2.0;
    icon(p, pos2(left + 9.0, rect.center().y), 9.0, which);
    p.galley(pos2(left + 26.0, rect.center().y - text.size().y / 2.0), text, TEXT);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

/// The list that drops down from a menu button.
pub fn drop_down(button: &Response, add: impl FnOnce(&mut egui::Ui)) {
    egui::Popup::menu(button).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(add);
}

/// One button per name, spread over the width, wrapping onto more rows when
/// they do not fit. `add` fills in the menu that drops from button `i`.
pub fn button_row(ui: &mut egui::Ui, names: &[String], mut add: impl FnMut(usize, &mut egui::Ui)) {
    if names.is_empty() {
        return;
    }
    let gap = 4.0;
    let available = ui.available_width();
    let widest = names.iter().map(|n| button_width(ui.painter(), n)).fold(0.0, f32::max);
    let needed: f32 = names.iter().map(|n| button_width(ui.painter(), n) + gap).sum();
    let per_row = if needed <= available { names.len() } else { ((available / (widest + gap)) as usize).max(1) };
    let rows = names.len().div_ceil(per_row);
    let per_row = names.len().div_ceil(rows);
    for (row, chunk) in names.chunks(per_row).enumerate() {
        // Share out the room left over once every name fits.
        let natural: Vec<f32> = chunk.iter().map(|n| button_width(ui.painter(), n)).collect();
        let spare = ((available - natural.iter().sum::<f32>() - gap * chunk.len() as f32) / chunk.len() as f32).max(0.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (i, name) in chunk.iter().enumerate() {
                let resp = big_button(ui, (natural[i] + spare).floor(), Icon::for_menu(name), name);
                drop_down(&resp, |ui| add(row * per_row + i, ui));
            }
        });
    }
}

/// One tab of the strip under the menu buttons.
pub fn tab(ui: &mut egui::Ui, label: &str, selected: bool) -> Response {
    let label = tr(label);
    let text = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(13.0), TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(text.size().x + 20.0, 22.0), Sense::click());
    let p = ui.painter();
    let fill = if selected {
        PRESSED
    } else if resp.hovered() {
        BUTTON_HOT
    } else {
        BUTTON
    };
    let round = CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 };
    p.rect_filled(rect, round, fill);
    p.rect_stroke(rect, round, Stroke::new(1.0, if selected { ACCENT } else { EDGE }), StrokeKind::Inside);
    p.galley(rect.center() - text.size() / 2.0, text, TEXT);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

/// The disk at the end of the tab strip. It is lit while there is something
/// unsaved.
pub fn save_button(ui: &mut egui::Ui, unsaved: bool) -> Response {
    let label = tr("Save");
    let text = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(13.0), TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(text.size().x + 36.0, 22.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() {
        BUTTON_HOT
    } else if unsaved {
        PRESSED
    } else {
        BUTTON
    };
    bevel(p, rect, fill, if unsaved { ACCENT } else { EDGE });

    // A floppy disk: the body, its shutter at the top and its label below.
    let disk = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(14.0, 14.0));
    p.rect_filled(disk, 2.0, ACCENT);
    let shutter = Rect::from_min_size(disk.min + vec2(3.5, 0.0), vec2(7.0, 5.0));
    p.rect_filled(shutter, 0.0, PANEL);
    p.rect_filled(Rect::from_min_size(shutter.min + vec2(4.0, 1.0), vec2(2.0, 3.0)), 0.0, TEXT);
    p.rect_filled(Rect::from_min_size(disk.min + vec2(2.5, 7.5), vec2(9.0, 6.5)), 0.0, TEXT);

    p.galley(pos2(rect.left() + 28.0, rect.center().y - text.size().y / 2.0), text, TEXT);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

/// The plug in the corner: red while nothing is connected.
pub fn connection_button(ui: &mut egui::Ui, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 22.0), Sense::click());
    let p = ui.painter();
    bevel(p, rect, BUTTON, EDGE);
    let c = rect.center();
    let colour = if on { Color32::from_rgb(86, 160, 84) } else { Color32::from_rgb(178, 52, 40) };
    p.circle_filled(c, 7.0, colour);
    if on {
        p.add(Shape::line(vec![c + vec2(-3.5, 0.0), c + vec2(-1.0, 3.0), c + vec2(4.0, -3.0)], Stroke::new(2.0, PANEL)));
    } else {
        p.text(c, Align2::CENTER_CENTER, "✖", FontId::proportional(10.0), Color32::WHITE);
    }
    resp
}
