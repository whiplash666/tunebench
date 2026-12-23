//! The pop-up settings windows.

use crate::app::{App, Discard};
use crate::lang::{tr, trf};
use crate::tune::Curve;
use eframe::egui::{self, pos2, vec2, Align2, Color32, DragValue, FontId, Sense, Shape, Stroke};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    Constants,
    Limiter,
    Fan,
    Ego,
    Accel,
    Cranking,
    Warmup,
    Idle,
    RealEngine,
    Help,
    Unsaved(Discard),
}

fn title(d: Dialog) -> &'static str {
    match d {
        Dialog::Constants => "Engine and injectors",
        Dialog::Limiter => "Rev limiter",
        Dialog::Fan => "Cooling fan",
        Dialog::Ego => "O2 sensor correction",
        Dialog::Accel => "Acceleration enrichment",
        Dialog::Cranking => "Cranking fuel",
        Dialog::Warmup => "Warmup enrichment",
        Dialog::Idle => "Idle speed target",
        Dialog::RealEngine => "Connect to a real engine",
        Dialog::Help => "How to use",
        Dialog::Unsaved(_) => "Unsaved changes",
    }
}

fn row(ui: &mut egui::Ui, label: &str, widget: impl egui::Widget) {
    ui.label(tr(label));
    ui.add(widget);
    ui.end_row();
}

fn form(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new("form").num_columns(2).spacing([18.0, 8.0]).show(ui, add);
}

/// A line graph whose points can be dragged up and down, with the numbers below.
fn curve_editor(ui: &mut egui::Ui, curve: &mut Curve, x_unit: &str, y_unit: &str, y_range: (f32, f32), live_x: Option<f32>) {
    let (y_min, y_max) = y_range;
    let (resp, p) = ui.allocate_painter(vec2(520.0, 230.0), Sense::click_and_drag());
    let plot = resp.rect.shrink2(vec2(34.0, 18.0));
    p.rect_filled(resp.rect, 6.0, Color32::from_rgb(14, 16, 21));
    let (x0, x1) = (curve.x[0], curve.x[curve.x.len() - 1]);
    let to_screen = |x: f32, y: f32| {
        pos2(
            plot.left() + (x - x0) / (x1 - x0) * plot.width(),
            plot.bottom() - ((y - y_min) / (y_max - y_min)).clamp(0.0, 1.0) * plot.height(),
        )
    };
    let font = FontId::proportional(11.0);
    for i in 0..=4 {
        let y = y_min + (y_max - y_min) * i as f32 / 4.0;
        let a = to_screen(x0, y);
        p.line_segment([a, to_screen(x1, y)], Stroke::new(1.0, Color32::from_gray(45)));
        p.text(a - vec2(5.0, 0.0), Align2::RIGHT_CENTER, format!("{y:.0}"), font.clone(), Color32::from_gray(150));
    }
    for &x in &curve.x {
        p.text(
            pos2(to_screen(x, y_min).x, plot.bottom() + 9.0),
            Align2::CENTER_CENTER,
            format!("{x:.0}"),
            font.clone(),
            Color32::from_gray(150),
        );
    }

    let drag_id = resp.id.with("point");
    if resp.drag_started() {
        if let Some(pos) = ui.input(|i| i.pointer.press_origin()) {
            let nearest = (0..curve.x.len())
                .map(|i| (i, to_screen(curve.x[i], curve.y[i]).distance(pos)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, d)) = nearest {
                if d < 20.0 {
                    ui.data_mut(|m| m.insert_temp(drag_id, i));
                }
            }
        }
    }
    if resp.dragged() {
        if let (Some(i), Some(pos)) = (ui.data(|m| m.get_temp::<usize>(drag_id)), resp.interact_pointer_pos()) {
            if i < curve.y.len() {
                let v = y_min + (plot.bottom() - pos.y) / plot.height() * (y_max - y_min);
                curve.y[i] = (v.clamp(y_min, y_max) * 10.0).round() / 10.0;
            }
        }
    }
    if resp.drag_stopped() {
        ui.data_mut(|m| m.remove::<usize>(drag_id));
    }

    let pts: Vec<_> = curve.x.iter().zip(&curve.y).map(|(&x, &y)| to_screen(x, y)).collect();
    p.add(Shape::line(pts.clone(), Stroke::new(2.0, Color32::from_rgb(255, 140, 60))));
    for pt in pts {
        p.circle_filled(pt, 5.0, Color32::WHITE);
    }
    if let Some(x) = live_x {
        let x = x.clamp(x0, x1);
        let pt = to_screen(x, curve.lookup(x));
        p.circle_stroke(pt, 8.0, Stroke::new(2.0, Color32::from_rgb(90, 190, 255)));
    }

    ui.add_space(6.0);
    egui::Grid::new("curve").spacing([4.0, 4.0]).show(ui, |ui| {
        ui.label(tr(x_unit));
        for x in &curve.x {
            ui.label(format!("{x:.0}"));
        }
        ui.end_row();
        ui.label(tr(y_unit));
        for y in &mut curve.y {
            ui.add(DragValue::new(y).range(y_min..=y_max).speed((y_max - y_min) / 400.0).max_decimals(1));
        }
        ui.end_row();
    });
    ui.weak(tr("Drag a point, or drag or double-click a number."));
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(kind) = app.dialog else { return };
    let mut open = true;
    let mut close = false;
    let connected_clt = app.sim.now.get(crate::channels::Ch::Clt);
    egui::Window::new(tr(title(kind)))
        .id(egui::Id::unique("dialog"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let s = &mut app.tune.settings;
            match kind {
                Dialog::Constants => {
                    form(ui, |ui| {
                        row(ui, "Cylinders", DragValue::new(&mut s.cylinders).range(1..=12));
                        row(ui, "Engine size", DragValue::new(&mut s.displacement_cc).range(50.0..=12000.0).suffix(" cc"));
                        row(ui, "Injector flow (each)", DragValue::new(&mut s.injector_cc_min).range(50.0..=3000.0).suffix(" cc/min"));
                        row(ui, "Injector opening delay", DragValue::new(&mut s.deadtime_ms).range(0.0..=3.0).speed(0.01).suffix(" ms"));
                        row(ui, "Squirts per engine cycle", DragValue::new(&mut s.squirts).range(1..=4));
                        row(ui, "Stoichiometric AFR", DragValue::new(&mut s.stoich).range(6.0..=18.0).speed(0.05));
                        row(ui, "Required fuel", DragValue::new(&mut s.req_fuel_ms).range(0.5..=30.0).speed(0.05).suffix(" ms"));
                        row(ui, "Redline", DragValue::new(&mut s.redline_rpm).range(1000.0..=12000.0).suffix(" rpm"));
                    });
                    ui.separator();
                    let calc = (s.calculated_req_fuel() * 10.0).round() / 10.0;
                    ui.horizontal(|ui| {
                        ui.label(trf("These figures give a required fuel of {} ms.", &[&format!("{calc:.1}")]));
                        if ui.button(tr("Use it")).clicked() {
                            s.req_fuel_ms = calc.clamp(0.5, 30.0);
                        }
                    });
                }
                Dialog::Limiter => form(ui, |ui| {
                    row(ui, "Soft limit (retard timing)", DragValue::new(&mut s.soft_limit_rpm).range(1000.0..=12000.0).suffix(" rpm"));
                    row(ui, "Timing removed", DragValue::new(&mut s.soft_limit_retard).range(0.0..=30.0).suffix(format!(" {}", tr("deg"))));
                    row(ui, "Hard limit (cut fuel)", DragValue::new(&mut s.rev_limit_rpm).range(1000.0..=12000.0).suffix(" rpm"));
                }),
                Dialog::Fan => {
                    form(ui, |ui| {
                        row(ui, "Switch on at", DragValue::new(&mut s.fan_on_c).range(60.0..=120.0).suffix(" °C"));
                        row(ui, "Switch off at", DragValue::new(&mut s.fan_off_c).range(50.0..=120.0).suffix(" °C"));
                    });
                    s.fan_off_c = s.fan_off_c.min(s.fan_on_c - 1.0);
                }
                Dialog::Ego => form(ui, |ui| {
                    row(ui, "Closed loop", egui::Checkbox::new(&mut s.ego_enabled, tr("Correct fuel using the O2 sensor")));
                    row(ui, "Largest correction", DragValue::new(&mut s.ego_authority_pct).range(0.0..=25.0).suffix(" %"));
                    row(ui, "Only when coolant above", DragValue::new(&mut s.ego_min_clt).range(0.0..=100.0).suffix(" °C"));
                }),
                Dialog::Accel => form(ui, |ui| {
                    row(ui, "Extra fuel", DragValue::new(&mut s.accel_enrich_pct).range(0.0..=60.0).suffix(" %"));
                    row(ui, "When throttle moves faster than", DragValue::new(&mut s.accel_threshold).range(5.0..=400.0).suffix(" %/s"));
                }),
                Dialog::Cranking => curve_editor(ui, &mut app.tune.cranking, "°C", "ms", (0.0, 25.0), Some(connected_clt)),
                Dialog::Warmup => curve_editor(ui, &mut app.tune.warmup, "°C", "fuel %", (80.0, 200.0), Some(connected_clt)),
                Dialog::Idle => curve_editor(ui, &mut app.tune.idle, "°C", "rpm", (500.0, 2000.0), Some(connected_clt)),
                Dialog::RealEngine => {
                    ui.set_width(440.0);
                    ui.horizontal(|ui| {
                        ui.label(tr("Engine computer"));
                        ui.selectable_value(&mut app.use_rusefi, false, "Speeduino");
                        ui.selectable_value(&mut app.use_rusefi, true, "rusEFI");
                    });
                    ui.label(tr("The app only reads. It cannot change anything on the engine."));
                    ui.colored_label(
                        Color32::from_rgb(255, 190, 60),
                        tr("Connect with the engine off: opening the cable restarts some boards."),
                    );
                    if app.use_rusefi {
                        ui.add_space(8.0);
                        ui.label(tr("rusEFI also needs the definition file of its firmware, rusefi.ini."));
                        ui.weak(tr("It is on the small drive the board shows when plugged in over USB."));
                        ui.horizontal(|ui| {
                            if ui.button(tr("Choose definition file…")).clicked() {
                                app.pick(ui.ctx(), crate::app::FileAction::Definition);
                            }
                            match &app.definition {
                                Some(Ok((name, _))) => {
                                    ui.label(name);
                                }
                                Some(Err(why)) => {
                                    ui.colored_label(Color32::from_rgb(240, 100, 90), why);
                                }
                                None => {
                                    ui.weak(tr("none chosen"));
                                }
                            }
                        });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(tr("Port"));
                        let shown = if app.port_choice.is_empty() { tr("none found") } else { app.port_choice.as_str() };
                        egui::ComboBox::from_id_salt("port").width(220.0).selected_text(shown).show_ui(ui, |ui| {
                            for p in app.ports.clone() {
                                ui.selectable_value(&mut app.port_choice, p.clone(), p);
                            }
                        });
                        if ui.button(tr("Look again")).clicked() {
                            app.list_ports();
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let ready = !app.port_choice.is_empty() && (!app.use_rusefi || matches!(app.definition, Some(Ok(_))));
                        if ui.add_enabled(ready, egui::Button::new(tr("Connect"))).clicked() {
                            app.connect_real(&app.port_choice.clone());
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Help => {
                    ui.label(tr("Gauges: right-click a dial to show something else on it."));
                    ui.label(tr("Tables: click or drag to select cells. A typed number fills several cells at once; one cell waits for Enter."));
                    form(ui, |ui| {
                        for (k, v) in [
                            ("Arrows (+ Shift)", "Move (extend) the selection"),
                            (".  /  ,", "One step up / down (also q / w); with Ctrl five steps"),
                            (">  /  <", "Raise / lower by 5 %"),
                            ("=  +  -  *", "Set to, add, subtract or multiply by a number you give"),
                            ("/", "Blend between the four corners"),
                            ("h  /  v", "Blend across each row / down each column"),
                            ("s", "Smooth (right-click the button to set how strongly)"),
                            ("f", "Copy the top left cell up and to the right"),
                            ("Ctrl+C / Ctrl+V", "Copy and paste cells"),
                            ("Ctrl+Z / Ctrl+Y", "Undo and redo"),
                            ("Ctrl+S / Ctrl+O", "Save and open a tune"),
                            ("Ctrl+B", "Burn"),
                            ("F5", "Start or stop logging"),
                        ] {
                            ui.strong(k);
                            ui.label(tr(v));
                            ui.end_row();
                        }
                    });
                    ui.separator();
                    ui.label(tr("Open tune also reads .msq files. The definition file for their firmware gives names, limits and menus."));
                    ui.label(tr("A practice engine is built in. Communications can also read a real Speeduino or rusEFI (read only)."));
                }
                Dialog::Unsaved(what) => {
                    ui.label(tr("The tune has changes that are not saved to a file."));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Save first")).clicked() {
                            // Saving may need a file name, so the person repeats the action after.
                            app.save(ui.ctx(), false);
                            close = true;
                        }
                        if ui.button(tr("Discard changes")).clicked() {
                            app.discard(ui.ctx(), what);
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
            }
        });
    if close || !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.dialog = None;
    }
}
