//! The "Tune Analyze Live" screen: auto-tune of the practice engine's table, or
//! of the open `.msq` file from the readings of a real engine (which is never
//! written to).

use super::{App, FileAction, PRACTICE_AXES};
use crate::autotune::{AutoTune, RESISTANCE};
use crate::channels::{Ch, Sample};
use crate::dialogs::Dialog;
use crate::ecudef::Filter;
use crate::lang::{tr, trf};
use crate::msq::Value;
use crate::sim::Flags;
use crate::table::draw_grid;
use crate::tune::Table;
use crate::tunefile::{TableRef, TuneFile};
use eframe::egui::{self, vec2, Color32, Sense, Stroke, StrokeKind};

const AMBER: Color32 = Color32::from_rgb(255, 190, 60);

/// What a tune file's fuel table is looked up with, besides engine speed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Load {
    /// Whatever load the engine computer says it is using (rusEFI).
    Engine,
    Map,
    Tps,
}

impl Load {
    fn name(self) -> &'static str {
        match self {
            Load::Engine => "Engine load (as the engine reports it)",
            Load::Map => "MAP (kPa)",
            Load::Tps => "Throttle (%)",
        }
    }

    fn value(self, s: &Sample, f: &Flags) -> f32 {
        match self {
            Load::Engine => f.table_load.unwrap_or(f32::NAN),
            Load::Map => s.get(Ch::Map),
            Load::Tps => s.get(Ch::Tps),
        }
    }
}

/// The fuel table (0) or target table (2) auto-tune works with: the ones the
/// definition's `[VeAnalyze]` section names, else the file's main ones.
fn table_of(file: &TuneFile, kind: usize) -> Result<(TableRef, Table), &'static str> {
    let missing = "This file has no fuel table that auto-tune can use.";
    let named = file.def.as_ref().and_then(|d| d.analyze.as_ref()).map(|a| if kind == 0 { &a.table } else { &a.target });
    let info = named.and_then(|id| file.table_for(id)).or_else(|| file.main_table(kind)).ok_or(missing)?;
    let numbers = |name: Option<&str>| -> Option<Vec<f32>> {
        Some(file.numbers(name?)?.iter().map(|&v| v as f32).collect())
    };
    let (Some(x), Some(y), Some(z)) = (numbers(info.x.as_deref()), numbers(info.y.as_deref()), numbers(Some(&info.z)))
    else {
        return Err(missing);
    };
    let rising = |a: &[f32]| a.len() > 1 && a.windows(2).all(|w| w[0] < w[1]);
    if !rising(&x) || !rising(&y) || z.len() != x.len() * y.len() {
        return Err("The fuel table's axes in this file do not count upwards, so auto-tune cannot use it.");
    }
    Ok((info, Table { x, y, z }))
}

/// Work out what a table's load axis is, or `None` if the file does not say.
fn guess_load(file: &TuneFile, info: &TableRef, engine_reports: bool) -> Option<Load> {
    if engine_reports {
        return Some(Load::Engine);
    }
    let units = info.y.as_deref().map_or_else(String::new, |n| file.meta(n).units).to_ascii_lowercase();
    let name = info.y_name.to_ascii_lowercase();
    if units.contains("kpa") {
        return Some(Load::Map);
    }
    if units.contains("tps") || name.contains("tps") || name.contains("throttle") {
        return Some(Load::Tps);
    }
    let algorithm = file.msq.index("algorithm").and_then(|i| match &file.msq.entries[i].value {
        Value::Text(t) => Some(t.to_ascii_lowercase()),
        Value::Numbers(_) => None,
    })?;
    if algorithm.contains("tps") || algorithm.contains("alpha") {
        Some(Load::Tps)
    } else if algorithm.contains("map") || algorithm.contains("speed") {
        Some(Load::Map)
    } else {
        None
    }
}

/// The AFR the file asks for at this moment, if it has a usable target table.
fn file_target(file: &TuneFile, ve_load: Load, s: &Sample, f: &Flags) -> Option<f32> {
    let (info, table) = table_of(file, 2).ok()?;
    let load = f.target_load.unwrap_or_else(|| guess_load(file, &info, false).unwrap_or(ve_load).value(s, f));
    let rpm = s.get(Ch::Rpm);
    if !load.is_finite() || !rpm.is_finite() {
        return None;
    }
    let stoich = match f.gasoline_afr {
        Some(_) => 14.7,
        None => file
            .value("stoich")
            .or_else(|| file.value("stoichRatioPrimary"))
            .filter(|v| (5.0..30.0).contains(v))
            .unwrap_or(14.7) as f32,
    };
    let v = table.lookup(rpm, load);
    // Values this small are lambda, not AFR.
    let afr = if v < 2.0 { v * stoich } else { v };
    (7.0..=25.0).contains(&afr).then_some(afr)
}

/// The engine's readings as auto-tune wants them: the table's load in the MAP
/// slot, and the file's own target with the mixture on the same scale.
fn live_sample(file: &TuneFile, load: Load, s: &Sample, f: &Flags) -> Sample {
    let mut live = *s;
    live.set(Ch::Map, load.value(s, f));
    if let Some(target) = file_target(file, load, s, f) {
        live.set(Ch::AfrTarget, target);
        if let Some(afr) = f.gasoline_afr {
            live.set(Ch::Afr, afr);
        }
    }
    live
}

/// The reading a definition's filter looks at, and what to say when it leaves a
/// moment out. `None` when the app does not read that value.
fn filtered_value(channel: &str, s: &Sample, f: &Flags) -> Option<(f32, &'static str)> {
    let ch = |c: Ch, why: &'static str| Some((s.get(c), why));
    match channel.to_ascii_lowercase().as_str() {
        "rpmvalue" | "rpm" => ch(Ch::Rpm, "Filtered: engine speed (definition file)"),
        "coolant" | "clt" => ch(Ch::Clt, "Filtered: coolant (definition file)"),
        "tpsvalue" | "tps" => ch(Ch::Tps, "Filtered: throttle position (definition file)"),
        "vbatt" | "batteryvoltage" => ch(Ch::Batt, "Filtered: battery voltage (definition file)"),
        "map" | "mapvalue" => ch(Ch::Map, "Filtered: manifold pressure (definition file)"),
        "pulsewidth" | "actuallastinjection" => ch(Ch::Pw, "Filtered: fuel pulse (definition file)"),
        "deltatps" => f.tps_change.map(|v| (v, "Filtered: throttle moving (definition file)")),
        _ => None,
    }
}

/// Operators as the original reads them.
fn matches(value: f64, op: &str, limit: f64) -> bool {
    match op {
        "=" => value == limit,
        ">" => value > limit,
        ">=" => value >= limit,
        "<" => value < limit,
        "<=" => value <= limit,
        "&" => (value as i64) & (limit as i64) == limit as i64,
        _ => false,
    }
}

/// Coolant has its own slider, set from the definition's filter.
fn coolant_minimum(filter: &Filter) -> bool {
    matches!(filter.channel.to_ascii_lowercase().as_str(), "coolant" | "clt") && filter.op == "<"
}

/// Why the definition's filters leave this moment out, if they do.
fn veto(filters: &[Filter], ve: &Table, s: &Sample, f: &Flags, load: f32) -> Option<&'static str> {
    let rpm = s.get(Ch::Rpm);
    let edge = |out: bool| out.then_some("Filtered: outside the table (definition file)");
    filters.iter().filter(|x| !coolant_minimum(x)).find_map(|x| match x.name.as_str() {
        "std_xAxisMin" => edge(rpm < ve.x[0]),
        "std_xAxisMax" => edge(rpm > ve.x[ve.nx() - 1]),
        "std_yAxisMin" => edge(load < ve.y[0]),
        "std_yAxisMax" => edge(load > ve.y[ve.ny() - 1]),
        _ => {
            let (value, why) = filtered_value(&x.channel, s, f)?;
            matches(f64::from(value), &x.op, x.value).then_some(why)
        }
    })
}

fn filters_of(file: &TuneFile) -> &[Filter] {
    file.def.as_ref().and_then(|d| d.analyze.as_ref()).map_or(&[], |a| &a.filters)
}

/// The filters in words, for the screen.
fn filter_summary(filters: &[Filter], s: &Sample, f: &Flags, online: bool) -> Option<String> {
    let listed: Vec<String> = filters
        .iter()
        .filter(|x| !x.channel.is_empty() && !coolant_minimum(x))
        .map(|x| {
            let unread = online && filtered_value(&x.channel, s, f).is_none();
            format!("{} {} {}{}", x.channel, x.op, x.value, tr(if unread { " (not read, so not applied)" } else { "" }))
        })
        .collect();
    (!listed.is_empty()).then(|| trf("Your definition file also leaves readings out when: {}.", &[&listed.join(", ")]))
}

/// One moment of a session on a file.
fn step_file(tuner: &mut AutoTune, file: &mut TuneFile, load: Load, dt: f32, s: &Sample, f: &Flags) {
    edit_fuel_table(file, |file, ve| {
        tuner.veto = veto(filters_of(file), ve, s, f, load.value(s, f));
        tuner.step(dt, ve, &live_sample(file, load, s, f), f);
        tuner.veto = None;
    });
}

/// Put the cells that differ into the file.
fn store(file: &mut TuneFile, name: &str, old: &[f32], new: &[f32]) {
    for (i, (new, old)) in new.iter().zip(old).enumerate() {
        if new != old {
            file.set_number(name, i, f64::from(*new));
        }
    }
}

/// Let `change` work on the file's fuel table and keep what it did.
fn edit_fuel_table(file: &mut TuneFile, change: impl FnOnce(&TuneFile, &mut Table)) {
    let Ok((info, mut ve)) = table_of(file, 0) else { return };
    let before = ve.z.clone();
    change(file, &mut ve);
    store(file, &info.z, &before, &ve.z);
}

enum Action {
    Start,
    Stop,
    PutBack,
    NewSession,
}

/// The buttons and settings both kinds of session share.
fn controls(
    ui: &mut egui::Ui,
    tuner: &mut AutoTune,
    cells: usize,
    can_start: bool,
    why_not: &str,
    new_session: &str,
) -> Option<Action> {
    let mut action = None;
    let started = tuner.start.is_some();
    ui.horizontal(|ui| {
        if tuner.running {
            if ui.button(tr("■ Stop auto-tune")).clicked() {
                action = Some(Action::Stop);
            }
        } else if ui
            .add_enabled(can_start, egui::Button::new(tr("▶ Start auto-tune")))
            .on_disabled_hover_text(tr(why_not))
            .clicked()
        {
            action = Some(Action::Start);
        }
        if ui
            .add_enabled(started, egui::Button::new(tr("Put the table back")))
            .on_hover_text(tr("Undo everything auto-tune changed in this session"))
            .clicked()
        {
            action = Some(Action::PutBack);
        }
        if ui.add_enabled(started, egui::Button::new(tr(new_session))).clicked() {
            action = Some(Action::NewSession);
        }
        if ui.button(tr("Unlock all cells")).clicked() {
            tuner.locked = vec![false; cells];
        }
    });
    ui.horizontal(|ui| {
        ui.label(tr("Cell change resistance:"));
        // The cells are weighed with this from the start of a session.
        ui.add_enabled_ui(tuner.start.is_none(), |ui| {
            egui::ComboBox::from_id_salt("resistance")
                .selected_text(tr(RESISTANCE[tuner.resistance].name))
                .show_ui(ui, |ui| {
                    for (i, level) in RESISTANCE.iter().enumerate() {
                        ui.selectable_value(&mut tuner.resistance, i, tr(level.name));
                    }
                });
        });
        ui.separator();
        ui.label(tr("Largest cell change:"));
        ui.add(egui::DragValue::new(&mut tuner.max_change).range(1.0..=200.0).suffix(" VE"));
        ui.add(egui::DragValue::new(&mut tuner.max_percent).range(1.0..=100.0).suffix(" %"));
        ui.separator();
        ui.add(egui::Slider::new(&mut tuner.min_clt, 0.0..=90.0).suffix(" °C").text(tr("Wait until coolant")));
    });
    action
}

fn status_row(ui: &mut egui::Ui, tuner: &AutoTune, ve: &Table, readings: Option<String>) {
    ui.horizontal(|ui| {
        ui.strong(tr(tuner.status));
        ui.separator();
        ui.label(trf("Cells changed: {}", &[&tuner.cells_changed(ve)]));
        ui.label(trf("Samples used: {}", &[&tuner.used]));
        if tuner.running {
            ui.label(trf("Table updates in {} s", &[&format!("{:.0}", tuner.seconds_to_update().ceil())]));
        }
        if let Some(text) = readings {
            ui.separator();
            ui.label(text);
        }
    });
    ui.weak(tr("Red cells got more fuel, blue cells less. Brighter in the small map means more time spent there. Click a cell to lock it."));
    ui.add_space(4.0);
}

/// The table with its changes, and beside it where the engine has spent time.
fn grids(
    ui: &mut egui::Ui,
    tuner: &mut AutoTune,
    ve: &Table,
    names: (&str, &str),
    decimals: usize,
    live: Option<(f32, f32)>,
) {
    let side = (ui.available_width() * 0.3).clamp(260.0, 560.0);
    egui::Panel::right("coverage").exact_size(side).show(ui, |ui| {
        ui.label(tr("Time spent in each cell"));
        let (resp, p) = ui.allocate_painter(ui.available_size(), Sense::hover());
        let most = tuner.cells.iter().map(|c| c.weight()).fold(1.0, f32::max);
        draw_grid(
            &p,
            resp.rect,
            ve,
            names,
            |c, r| {
                let h = tuner.cells.get(r * ve.nx() + c).map_or(0.0, |cell| cell.weight());
                if h <= 0.0 {
                    Color32::from_rgb(42, 46, 55)
                } else {
                    let t = (h / most).sqrt();
                    Color32::from_rgb((40. + 70. * t) as u8, (80. + 170. * t) as u8, (70. + 80. * t) as u8)
                }
            },
            |_, _| String::new(),
        );
    });
    egui::CentralPanel::default().show(ui, |ui| {
        let (resp, p) = ui.allocate_painter(ui.available_size(), Sense::click());
        let start = tuner.start.as_ref();
        let g = draw_grid(
            &p,
            resp.rect,
            ve,
            names,
            |c, r| {
                let before = start.and_then(|s| s.get(r * ve.nx() + c));
                let change = before.map_or(0.0, |b| ve.get(c, r) - b);
                let k = (change.abs() / 8.0).min(1.0);
                let base = [190.0, 194.0, 202.0];
                let end = if change > 0.0 { [240.0, 95.0, 80.0] } else { [85.0, 150.0, 240.0] };
                let m = |i: usize| (base[i] + (end[i] - base[i]) * if change.abs() < 0.05 { 0.0 } else { k.max(0.2) }) as u8;
                Color32::from_rgb(m(0), m(1), m(2))
            },
            |c, r| format!("{:.decimals$}", ve.get(c, r)),
        );
        for r in 0..ve.ny() {
            for c in 0..ve.nx() {
                if tuner.locked.get(r * ve.nx() + c) == Some(&true) {
                    let cell = g.cell(c, r).shrink(1.5);
                    p.rect_stroke(cell, 0.0, Stroke::new(2.0, Color32::from_rgb(20, 20, 20)), StrokeKind::Inside);
                    p.line_segment([cell.left_top(), cell.left_top() + vec2(7.0, 7.0)], Stroke::new(2.0, Color32::BLACK));
                }
            }
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos().filter(|p| g.cells.contains(*p)) {
                let (c, r) = g.hit(pos, ve.nx());
                tuner.locked.resize(ve.z.len(), false);
                tuner.locked[r * ve.nx() + c] ^= true;
            }
        }
        if let Some((rpm, load)) = live {
            let pt = g.point(ve, rpm, load);
            p.circle_filled(pt, 6.0, Color32::from_rgba_unmultiplied(255, 255, 255, 200));
            p.circle_stroke(pt, 6.0, Stroke::new(2.0, Color32::BLACK));
        }
    });
}

impl App {
    pub(super) fn autotune_screen(&mut self, ui: &mut egui::Ui) {
        if self.msq.is_some() {
            self.file_autotune(ui);
        } else {
            self.practice_autotune(ui);
        }
    }

    /// Stop whichever session is running, writing in what it had worked out.
    pub(super) fn stop_tuning(&mut self) {
        if !self.tuner.read_only {
            self.tuner.stop(&mut self.tune.ve);
        } else if let Some(v) = &mut self.msq {
            edit_fuel_table(&mut v.file, |_, ve| self.tuner.stop(ve));
        }
    }

    /// One moment of the real engine for a session on the open file.
    pub(super) fn tune_file(&mut self, dt: f32) {
        let Some(v) = &mut self.msq else { return };
        let Ok((info, _)) = table_of(&v.file, 0) else { return };
        let engine_reports = self.sim.flags.table_load.is_some();
        let Some(load) = self.tune_load.or_else(|| guess_load(&v.file, &info, engine_reports)) else { return };
        step_file(&mut self.tuner, &mut v.file, load, dt, &self.sim.now, &self.sim.flags);
    }

    /// Start from the coolant minimum of the open file's definition.
    pub(super) fn adopt_definition_filters(&mut self) {
        let file = self.msq.as_ref().map(|v| filters_of(&v.file));
        let minimum = file.and_then(|f| f.iter().find(|x| coolant_minimum(x))).map(|x| x.value as f32);
        self.tuner.min_clt = minimum.unwrap_or(AutoTune::default().min_clt);
    }

    fn practice_autotune(&mut self, ui: &mut egui::Ui) {
        let can_start = self.practice();
        let why_not = "Works with the practice engine. To tune from a real engine, open its .msq file first.";
        let cells = self.tune.ve.z.len();
        match controls(ui, &mut self.tuner, cells, can_start, why_not, "Keep changes, new session") {
            Some(Action::Start) => self.tuner.begin(&self.tune.ve, false),
            Some(Action::Stop) => self.stop_tuning(),
            Some(Action::PutBack) => {
                if let Some(start) = &self.tuner.start {
                    self.editors[0].remember(&self.tune.ve);
                    self.tune.ve.z = start.clone();
                }
                self.tuner.reset();
            }
            Some(Action::NewSession) => self.tuner.reset(),
            None => {}
        }
        let readings = self.online().then(|| {
            trf(
                "AFR {} · target {}",
                &[&format!("{:.1}", self.sim.now.get(Ch::Afr)), &format!("{:.1}", self.sim.now.get(Ch::AfrTarget))],
            )
        });
        status_row(ui, &self.tuner, &self.tune.ve, readings);
        let live = self.live_point();
        grids(ui, &mut self.tuner, &self.tune.ve, PRACTICE_AXES, 0, live);
    }

    fn file_autotune(&mut self, ui: &mut egui::Ui) {
        let online = self.link.is_some() && self.online();
        let Some(v) = &self.msq else { return };
        if v.file.def.is_none() {
            ui.label(tr("Auto-tune needs the definition (.ini) file that belongs to this tune, to know what the numbers mean."));
            if ui.button(tr("Choose definition file…")).clicked() {
                let ctx = ui.ctx().clone();
                self.pick(&ctx, FileAction::MsqDefinition);
            }
            return;
        }
        let (info, ve) = match table_of(&v.file, 0) {
            Ok(t) => t,
            Err(why) => {
                ui.label(tr(why));
                return;
            }
        };
        let engine_reports = self.sim.flags.table_load.is_some();
        let load = self.tune_load.or_else(|| guess_load(&v.file, &info, engine_reports));
        let decimals = v.file.meta(&info.z).digits.min(2);
        let summary = filter_summary(filters_of(&v.file), &self.sim.now, &self.sim.flags, online);
        let file_name = v.file.name();
        let file_signature = v.file.msq.signature.trim().to_string();

        ui.strong(trf("Reads your engine and corrects the fuel table in {}. Nothing is sent to the engine.", &[&file_name]));
        ui.label(tr("Before you start, the file must hold the same fuel table the engine is running. When you are done: stop, save the file (File menu), load it into the engine with your usual tuning program, then press “Loaded into engine”."));
        let engine_signature = self.link.as_ref().and_then(|l| l.signature.clone());
        match &engine_signature {
            None => {
                ui.horizontal(|ui| {
                    if ui.button(tr("Connect your engine…")).clicked() {
                        self.list_ports();
                        self.dialog = Some(Dialog::RealEngine);
                    }
                    if file_signature.starts_with("MS") {
                        ui.colored_label(
                            AMBER,
                            "This file is for a MegaSquirt computer. Only Speeduino and rusEFI engines can be read, so auto-tune cannot run with it.",
                        );
                    }
                });
            }
            Some(s) if s.trim() != file_signature => {
                ui.colored_label(
                    AMBER,
                    trf("The engine says it runs “{}”, but this file is for “{}”. Check this is the right file.", &[&s.trim(), &file_signature]),
                );
            }
            Some(_) => {}
        }
        if let Some(text) = summary {
            ui.weak(text);
        }
        ui.horizontal(|ui| {
            ui.label(tr("The table's load axis is:"));
            ui.add_enabled_ui(self.tuner.start.is_none(), |ui| {
                egui::ComboBox::from_id_salt("load")
                    .selected_text(tr(load.map_or("choose one", Load::name)))
                    .show_ui(ui, |ui| {
                        for choice in [Load::Engine, Load::Map, Load::Tps] {
                            if (choice != Load::Engine || engine_reports)
                                && ui.selectable_label(load == Some(choice), tr(choice.name())).clicked()
                            {
                                self.tune_load = Some(choice);
                            }
                        }
                    });
            });
            ui.separator();
            ui.checkbox(&mut self.tuner.check_ve, tr("Skip readings where the engine's fuel value does not match the file"));
        });

        let can_start = online && load.is_some();
        let why_not = if online { "Choose the table's load axis first" } else { "Connect your engine first" };
        let action = controls(ui, &mut self.tuner, ve.z.len(), can_start, why_not, "Loaded into engine: new session");
        match action {
            Some(Action::Start) => {
                // Keep the load axis for the whole session.
                self.tune_load = load;
                self.tuner.begin(&ve, true);
            }
            Some(Action::Stop) => self.stop_tuning(),
            Some(Action::PutBack) => {
                if let (Some(v), Some(start)) = (&mut self.msq, &self.tuner.start) {
                    edit_fuel_table(&mut v.file, |_, ve| {
                        if ve.z.len() == start.len() {
                            ve.z.clone_from(start);
                        }
                    });
                }
                self.tuner.reset();
            }
            Some(Action::NewSession) => self.tuner.reset(),
            None => {}
        }

        // The buttons may have changed the table.
        let Some(Ok((_, ve))) = self.msq.as_ref().map(|v| table_of(&v.file, 0)) else { return };
        let point = load.filter(|_| online && self.sim.flags.running).map(|load| {
            (self.sim.now.get(Ch::Rpm), load.value(&self.sim.now, &self.sim.flags))
        });
        let point = point.filter(|p| p.0.is_finite() && p.1.is_finite());
        let readings = match (&self.msq, load) {
            (Some(v), Some(load)) if online => {
                let live = live_sample(&v.file, load, &self.sim.now, &self.sim.flags);
                let mut text = trf(
                    "AFR {} · target {}",
                    &[&format!("{:.1}", live.get(Ch::Afr)), &format!("{:.1}", live.get(Ch::AfrTarget))],
                );
                let reported = live.get(Ch::Ve);
                if let Some((rpm, at)) = point.filter(|_| reported > 0.0) {
                    let running = self.tuner.start.as_ref().filter(|s| s.len() == ve.z.len());
                    let table = Table { x: ve.x.clone(), y: ve.y.clone(), z: running.unwrap_or(&ve.z).clone() };
                    text += &trf(
                        " · fuel value: engine {}, file {}",
                        &[&format!("{reported:.0}"), &format!("{:.0}", table.lookup(rpm, at))],
                    );
                }
                Some(text)
            }
            _ => None,
        };
        status_row(ui, &self.tuner, &ve, readings);
        let names = ("Engine speed (rpm)", load.map_or("Load", Load::name));
        grids(ui, &mut self.tuner, &ve, names, decimals, point);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecudef::EcuDef;
    use std::path::PathBuf;

    const INI: &str = r#"
[MegaTune]
   signature = "Test 1"
[Constants]
page = 1
   veTable   = array, U08, 0, [2x2], "%", 1.0, 0, 0, 255, 0
   afrTable  = array, U08, 4, [2x2], "AFR", 0.1, 0, 7, 25, 1
   rpmBins   = array, U16, 8, [2], "rpm", 1.0, 0, 0, 16000, 0
   loadBins  = array, U08, 12, [2], "kPa", 1.0, 0, 0, 255, 0
[TableEditor]
   table = veTableTbl, veTableMap, "VE Table", 1
      xBins = rpmBins, rpm
      yBins = loadBins, fuelLoad
      zBins = veTable
   table = afrTableTbl, afrTableMap, "AFR Table", 1
      xBins = rpmBins, rpm
      yBins = loadBins, fuelLoad
      zBins = afrTable
[VeAnalyze]
   veAnalyzeMap = veTableTbl, afrTableTbl, afr, ego, { 1 }
   filter = minCltFilter, "Minimum CLT", coolant,		<		, 60,		, true
   filter = deltaTps, "dTPS", deltaTps		>		, 50,		, true
   filter = VBatt, "VBatt", VBatt		<		, 12,		, true
   filter = std_Custom
"#;

    fn file() -> TuneFile {
        let array = |name: &str, rows: usize, cols: usize, values: &str| {
            format!(r#"<constant name="{name}" rows="{rows}" cols="{cols}">{values}</constant>"#)
        };
        let text = format!(
            r#"<?xml version="1.0"?><msq xmlns="http://www.msefi.com/:msq"><versionInfo signature="Test 1"/><page number="0">{}{}{}{}</page></msq>"#,
            array("veTable", 2, 2, "50 50 50 50"),
            array("afrTable", 2, 2, "14.0 14.0 14.0 14.0"),
            array("rpmBins", 2, 1, "1000 7000"),
            array("loadBins", 2, 1, "20 100"),
        );
        let mut demo = TuneFile::from_text(&text, EcuDef::parse(INI, &[]).unwrap());
        demo.path = PathBuf::from("demo.msq");
        demo
    }

    #[test]
    fn the_load_axis_comes_from_the_file_unless_the_engine_reports_it() {
        let file = file();
        let (info, ve) = table_of(&file, 0).unwrap();
        assert_eq!((ve.nx(), ve.ny()), (2, 2));
        assert_eq!(guess_load(&file, &info, false), Some(Load::Map));
        assert_eq!(guess_load(&file, &info, true), Some(Load::Engine));
    }

    fn reading() -> Sample {
        let mut s = Sample::default();
        // The engine's own target (14.7) is not the file's (14.0).
        let readings = [(Ch::Rpm, 4000.), (Ch::Map, 60.), (Ch::Clt, 85.), (Ch::Pw, 5.), (Ch::Afr, 15.4)];
        let more = [(Ch::AfrTarget, 14.7), (Ch::Ego, 100.), (Ch::Ve, 50.), (Ch::Batt, 14.0)];
        for (c, v) in readings.into_iter().chain(more) {
            s.set(c, v);
        }
        s
    }

    #[test]
    fn the_definitions_filters_leave_readings_out() {
        let file = file();
        let filters = filters_of(&file);
        assert_eq!(filters.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["minCltFilter", "deltaTps", "VBatt", "std_Custom"]);
        assert_eq!((filters[1].op.as_str(), filters[1].value), (">", 50.0));
        let ve = table_of(&file, 0).unwrap().1;
        let (mut s, mut f) = (reading(), Flags::default());
        assert_eq!(veto(filters, &ve, &s, &f, 60.0), None);
        f.tps_change = Some(80.0);
        assert!(veto(filters, &ve, &s, &f, 60.0).unwrap().contains("throttle moving"));
        f.tps_change = None;
        s.set(Ch::Batt, 11.0);
        assert!(veto(filters, &ve, &s, &f, 60.0).unwrap().contains("battery"));
        // Coolant is the slider's job.
        s.set(Ch::Batt, 14.0);
        s.set(Ch::Clt, 20.0);
        assert_eq!(veto(filters, &ve, &s, &f, 60.0), None);
    }

    #[test]
    fn rusefi_mixture_is_compared_on_the_target_tables_scale() {
        let file = file();
        let f = Flags { gasoline_afr: Some(15.0), target_load: Some(40.0), ..Flags::default() };
        let live = live_sample(&file, Load::Map, &reading(), &f);
        assert_eq!((live.get(Ch::Afr), live.get(Ch::AfrTarget)), (15.0, 14.0));
    }

    #[test]
    fn a_session_on_a_file_corrects_its_fuel_table_from_its_own_target() {
        let mut file = file();
        let s = reading();
        let f = Flags { running: true, ..Flags::default() };
        let mut tuner = AutoTune::default();
        tuner.begin(&table_of(&file, 0).unwrap().1, true);
        for _ in 0..600 {
            step_file(&mut tuner, &mut file, Load::Map, 0.1, &s, &f);
        }
        // 50 × 15.4 / 14.0, written once and not again and again.
        assert_eq!(file.numbers("veTable").unwrap(), [55.0; 4]);
        assert!(file.dirty());
    }
}
