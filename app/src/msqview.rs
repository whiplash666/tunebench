//! The screens for an open `.msq`: menus, tables, curves, settings pages.

use crate::lang::{tr, trf};
use crate::theme;
use crate::ecudef::{Class, Part};
use crate::msq::Value;
use crate::reqfuel;
use crate::surface::View3d;
use crate::table::{axis_number, Editor, Spec};
use crate::tune::Table;
use crate::tunefile::{CurveRef, TableRef, TuneFile};
use eframe::egui::{self, pos2, vec2, Align2, Color32, ComboBox, DragValue, FontId, RichText, Sense, Shape, Stroke};

const CHANGED: Color32 = Color32::from_rgb(255, 190, 60);

#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Info,
    All,
    Table(String),
    Curve(String),
    Dialog(String),
}

/// Something the app around these screens has to do.
#[derive(Clone, PartialEq)]
pub enum Ask {
    Definition,
    /// A test or stimulator button: its label and command name.
    Command(String, String),
}

/// Buttons that only stop something.
pub fn is_stop(command: &str) -> bool {
    matches!(command, "cmd_test_cancel" | "cmd_disable_self_stim" | "cmd_stop_engine")
}

/// The buttons this app will press: component tests and the stimulator.
/// Resets, formatting, firmware and calibrations stay greyed out.
pub fn is_allowed(command: &str) -> bool {
    is_stop(command) || command.starts_with("cmd_test_") || matches!(command, "cmd_enable_self_stim" | "cmd_enable_ext_stim")
}

/// The text of a comment, without any HTML around it.
fn plain(comment: &str) -> String {
    if !comment.trim_start().starts_with("<html") {
        return comment.to_string();
    }
    let mut out = String::new();
    let mut inside = false;
    for c in comment.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join("\n")
}

pub struct View {
    pub file: TuneFile,
    /// A rusEFI is answering, so test buttons can be pressed.
    pub live_buttons: bool,
    pressed: Option<(String, String)>,
    pub selected: Item,
    search: String,
    editor: Editor,
    /// The table the editor's undo history belongs to.
    editing: String,
    view3d: View3d,
    edit_axes: bool,
    /// Calculator inputs: engine cc, injector cc/min, air/fuel ratio.
    calc: [f64; 3],
}

/// An open table as the editor needs it.
pub struct Open {
    pub info: TableRef,
    pub table: Table,
    pub spec: Spec,
    pub x_title: String,
    pub y_title: String,
}

fn titled(name: &str, units: &str) -> String {
    let (name, units) = (tr(name), tr(units));
    match (name.is_empty(), units.is_empty()) {
        (false, false) if name.eq_ignore_ascii_case(units) => units.to_string(),
        (false, false) => format!("{name} ({units})"),
        (false, true) => name.to_string(),
        (true, _) => units.to_string(),
    }
}

impl View {
    pub fn new(file: TuneFile) -> Self {
        let selected = file.main_table(0).map_or(Item::Info, |t| Item::Table(t.z));
        // A file that loaded with warnings shows them first.
        let selected = if file.notes.is_empty() { selected } else { Item::Info };
        let spec = Spec { lo: 0.0, hi: 1.0, step: 1.0, decimals: 0 };
        View {
            file,
            live_buttons: false,
            pressed: None,
            selected,
            search: String::new(),
            editor: Editor::new(spec),
            editing: String::new(),
            view3d: View3d::default(),
            edit_axes: false,
            calc: [0.0; 3],
        }
    }

    pub fn select_main(&mut self, kind: usize) {
        match self.file.main_table(kind) {
            Some(t) => self.selected = Item::Table(t.z),
            None => self.selected = Item::Info,
        }
    }

    /// What a menu entry opens, if this app can show it.
    fn item_for(&self, id: &str) -> Option<Item> {
        if let Some(t) = self.file.table_for(id) {
            return Some(Item::Table(t.z));
        }
        let def = self.file.def.as_ref()?;
        if self.file.curves().iter().any(|c| c.id == id) {
            return Some(Item::Curve(id.to_string()));
        }
        if id == "std_constants" && self.has_engine_panel() {
            return Some(Item::Dialog("std_injection".into()));
        }
        def.dialogs.contains_key(id).then(|| Item::Dialog(id.to_string()))
    }

    /// The table that is showing, ready for the editor.
    pub fn open_table(&self) -> Option<Open> {
        let Item::Table(z) = &self.selected else { return None };
        let info = self.file.tables().iter().find(|t| &t.z == z)?.clone();
        let e = &self.file.msq.entries[self.file.msq.index(z)?];
        let (nx, ny) = (e.cols, e.rows);
        let axis = |name: &Option<String>, n: usize| -> Vec<f32> {
            match name.as_deref().and_then(|a| self.file.numbers(a)) {
                Some(v) => v.iter().map(|&v| v as f32).collect(),
                None => (0..n).map(|i| i as f32).collect(),
            }
        };
        let z_values: Vec<f32> = e.numbers()?.iter().map(|&v| v as f32).collect();
        let table = Table { x: axis(&info.x, nx), y: axis(&info.y, ny), z: z_values };
        let meta = self.file.meta(z);
        let decimals = meta.digits.min(4);
        let step = 10f32.powi(-(decimals as i32)).max(meta.step.unwrap_or(0.0) as f32);
        let spec = Spec {
            lo: meta.lo.map_or(-1e9, |v| v as f32),
            hi: meta.hi.map_or(1e9, |v| v as f32),
            step,
            decimals,
        };
        let units = |name: &Option<String>| name.as_deref().map_or(String::new(), |a| self.file.meta(a).units);
        Some(Open {
            x_title: titled(&info.x_name, &units(&info.x)),
            y_title: titled(&info.y_name, &units(&info.y)),
            table,
            spec,
            info,
        })
    }

    /// Put the cells the editor changed back into the file.
    pub fn store(&mut self, z: &str, table: &Table) {
        let Some(old) = self.file.numbers(z).map(<[f64]>::to_vec) else { return };
        for (i, (new, old)) in table.z.iter().zip(old).enumerate() {
            if *new != old as f32 {
                self.file.set_number(z, i, f64::from(*new));
            }
        }
    }

    // ---- menus and the list on the left ----------------------------------

    /// The row of menus the firmware defines.
    /// Put `text` in the settings search box and show what it finds.
    pub fn search(&mut self, text: &str) {
        self.search = text.to_string();
        self.selected = Item::All;
    }

    /// The row of menu buttons: the firmware's own menus.
    pub fn menus(&mut self, ui: &mut egui::Ui) {
        // Each menu that has something in it, by position in the definition.
        let mut shown: Vec<(Option<usize>, String)> = vec![];
        if let Some(def) = &self.file.def {
            for (i, menu) in def.menus.iter().enumerate() {
                let visible = menu.items.iter().filter(|x| self.file.holds(x.visible.as_deref()));
                if visible.into_iter().any(|x| self.item_for(&x.target).is_some()) {
                    shown.push((Some(i), menu.title.clone()));
                }
            }
        } else {
            shown.push((None, "Tables".into()));
        }
        // The app's own two entries go in a "View" menu.
        let view = match shown.iter().position(|m| m.1.eq_ignore_ascii_case("view")) {
            Some(i) => i,
            None => {
                shown.push((None, "View".into()));
                shown.len() - 1
            }
        };
        let names: Vec<String> = shown.iter().map(|m| m.1.clone()).collect();
        let mut chosen = None;
        theme::button_row(ui, &names, |at, ui| {
            egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                match (shown[at].0, &self.file.def) {
                    (Some(i), Some(def)) => {
                        for item in def.menus[i].items.iter().filter(|x| self.file.holds(x.visible.as_deref())) {
                            if item.target.is_empty() {
                                if item.label.is_empty() {
                                    ui.separator();
                                } else {
                                    ui.strong(tr(&item.label));
                                }
                                continue;
                            }
                            let Some(target) = self.item_for(&item.target) else { continue };
                            let label = self.menu_label(&item.label, &target);
                            let label = tr(&label);
                            let label = if item.depth > 0 { format!("    {label}") } else { label.to_string() };
                            let enabled = self.file.holds(item.enable.as_deref());
                            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                chosen = Some(target);
                                ui.close();
                            }
                        }
                    }
                    _ if names[at] == "Tables" => {
                        for t in self.file.tables() {
                            if ui.button(tr(&t.title)).clicked() {
                                chosen = Some(Item::Table(t.z.clone()));
                                ui.close();
                            }
                        }
                    }
                    _ => {}
                }
                if at == view {
                    if shown[at].0.is_some() {
                        ui.separator();
                    }
                    for (label, item) in [("All settings", Item::All), ("Tune information", Item::Info)] {
                        if ui.button(tr(label)).clicked() {
                            chosen = Some(item);
                            ui.close();
                        }
                    }
                }
            });
        });
        if let Some(c) = chosen {
            self.selected = c;
        }
    }

    fn menu_label(&self, label: &str, target: &Item) -> String {
        if !label.is_empty() {
            return label.to_string();
        }
        self.title_of(target)
    }

    fn title_of(&self, item: &Item) -> String {
        match item {
            Item::Info => "Tune information".into(),
            Item::All => "All settings".into(),
            Item::Table(z) => self.file.tables().iter().find(|t| &t.z == z).map_or_else(|| z.clone(), |t| t.title.clone()),
            Item::Curve(id) => self.file.curves().iter().find(|c| &c.id == id).map_or_else(|| id.clone(), |c| c.title.clone()),
            Item::Dialog(id) if id == "std_injection" => "Engine Constants".into(),
            Item::Dialog(id) => self
                .file
                .def
                .as_ref()
                .and_then(|d| d.dialogs.get(id))
                .map(|d| d.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| id.clone()),
        }
    }

    fn side(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr("Search…")).desired_width(f32::INFINITY));
        let needle = self.search.to_lowercase();
        let mut chosen = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut entry = |ui: &mut egui::Ui, me: &View, label: &str, item: Item| {
                if ui.selectable_label(me.selected == item, tr(label)).clicked() {
                    chosen = Some(item);
                }
            };
            entry(ui, self, "ℹ Tune information", Item::Info);
            entry(ui, self, "☰ All settings", Item::All);
            let hit = |s: &str| [s, tr(s)].iter().any(|n| n.to_lowercase().contains(&needle));
            let group = |ui: &mut egui::Ui, title: &str, open: bool, add: &mut dyn FnMut(&mut egui::Ui)| {
                egui::CollapsingHeader::new(title)
                    .default_open(open)
                    .open((!needle.is_empty()).then_some(true))
                    .show(ui, |ui| add(ui));
            };
            let tables: Vec<_> = self.file.tables().iter().filter(|t| !self.file.hidden(&t.z) && (hit(&t.title) || hit(&t.z))).collect();
            let curves: Vec<_> = self.file.curves().iter().filter(|c| hit(&c.title)).collect();
            group(ui, &trf("Tables ({})", &[&tables.len()]), true, &mut |ui| {
                for t in &tables {
                    entry(ui, self, &t.title, Item::Table(t.z.clone()));
                }
            });
            if self.file.def.is_some() {
                group(ui, &trf("Curves ({})", &[&curves.len()]), false, &mut |ui| {
                    for c in &curves {
                        entry(ui, self, &c.title, Item::Curve(c.id.clone()));
                    }
                });
                let mut pages: Vec<(String, String)> = vec![];
                if let Some(def) = &self.file.def {
                    for item in def.menus.iter().flat_map(|m| &m.items) {
                        if def.dialogs.contains_key(&item.target) && self.file.holds(item.visible.as_deref()) {
                            let title = self.menu_label(&item.label, &Item::Dialog(item.target.clone()));
                            if hit(&title) && !pages.iter().any(|p| p.0 == item.target) {
                                pages.push((item.target.clone(), title));
                            }
                        }
                    }
                }
                group(ui, &trf("Settings pages ({})", &[&pages.len()]), false, &mut |ui| {
                    for (id, title) in &pages {
                        entry(ui, self, title, Item::Dialog(id.clone()));
                    }
                });
            }
        });
        if let Some(c) = chosen {
            self.selected = c;
        }
    }

    // ---- the middle of the window ----------------------------------------

    pub fn show(&mut self, ui: &mut egui::Ui, live: Option<(f32, f32)>, show_3d: &mut bool, keys: bool) -> Option<Ask> {
        egui::Panel::left("msq-list").resizable(true).default_size(250.0).show(ui, |ui| self.side(ui));
        let mut ask = None;
        egui::CentralPanel::default().show(ui, |ui| {
            let item = self.selected.clone();
            if !matches!(item, Item::Table(_)) {
                ui.heading(tr(&self.title_of(&item)));
                ui.separator();
            }
            match item {
                Item::Table(_) => self.table(ui, live, show_3d, keys),
                Item::All => self.all(ui),
                Item::Info => ask = self.info(ui),
                Item::Curve(id) => {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.curve(ui, &id));
                }
                Item::Dialog(id) => {
                    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                        if self.dialog(ui, &id, true, 0) {
                            ui.add_space(6.0);
                            ui.weak(tr("Test buttons work while a rusEFI is connected; the others stay greyed out."));
                        }
                    });
                }
            }
        });
        if let Some((label, command)) = self.pressed.take() {
            ask = Some(Ask::Command(label, command));
        }
        ask
    }

    fn table(&mut self, ui: &mut egui::Ui, live: Option<(f32, f32)>, show_3d: &mut bool, keys: bool) {
        let Some(mut open) = self.open_table() else {
            ui.label(tr("This table is not in the file."));
            return;
        };
        let z = open.info.z.clone();
        if self.editing != z {
            self.editor = Editor::new(open.spec);
            self.editing = z.clone();
        }
        self.editor.spec = open.spec;
        let meta = self.file.meta(&z);
        ui.horizontal(|ui| {
            ui.heading(tr(&open.info.title));
            ui.weak(titled(&z, &meta.units));
            if let Some(help) = self.file.def.as_ref().and_then(|d| d.help.get(&z)) {
                ui.label(tr("❓")).on_hover_text(help);
            }
        });
        if open.info.x.is_none() || open.info.y.is_none() {
            ui.colored_label(CHANGED, tr("The axis values are not known without the definition file, so cells are numbered."));
        }
        self.editor.toolbar(ui, &mut open.table);
        let names = (open.x_title.as_str(), open.y_title.as_str());
        let axes_height = if self.edit_axes { 66.0 } else { 0.0 };
        let h = (ui.available_height() - 34.0 - axes_height).max(200.0);
        let w = ui.available_width();
        let grid_w = if *show_3d { w * 0.66 } else { w };
        ui.horizontal(|ui| {
            ui.allocate_ui(vec2(grid_w, h), |ui| {
                ui.set_min_size(vec2(grid_w, h));
                self.editor.grid(ui, &mut open.table, names, live, keys);
            });
            if *show_3d {
                let w = ui.available_width();
                ui.allocate_ui(vec2(w, h), |ui| {
                    ui.set_min_size(vec2(w, h));
                    self.view3d.show(ui, &open.table, names, self.editor.selection(), live);
                });
            }
        });
        self.store(&z, &open.table);
        ui.horizontal(|ui| {
            ui.toggle_value(show_3d, tr("3D View"));
            if open.info.x.is_some() || open.info.y.is_some() {
                ui.toggle_value(&mut self.edit_axes, tr("Edit axis values"));
            }
            if let Some((rpm, load)) = live {
                ui.separator();
                ui.label(trf(
                    "{} rpm, {} kPa → {}",
                    &[&format!("{rpm:.0}"), &format!("{load:.0}"), &format!("{:.*}", open.spec.decimals, open.table.lookup(rpm, load))],
                ));
            }
        });
        if self.edit_axes {
            for name in [&open.info.x, &open.info.y].into_iter().flatten() {
                egui::ScrollArea::horizontal().id_salt(name).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{name}:"));
                        for i in 0..self.file.numbers(name).map_or(0, <[f64]>::len) {
                            self.number(ui, name, i, false);
                        }
                    });
                });
            }
        }
    }

    /// A box for one number of a setting.
    fn number(&mut self, ui: &mut egui::Ui, name: &str, at: usize, units: bool) {
        let Some(old) = self.file.numbers(name).and_then(|n| n.get(at).copied()) else { return };
        let meta = self.file.meta(name);
        let changed = self.file.msq.index(name).is_some_and(|i| {
            let e = &self.file.msq.entries[i];
            matches!(&e.saved, Value::Numbers(s) if s.get(at) != Some(&old))
        });
        let mut v = old;
        let speed = meta.step.unwrap_or(0.0).max(10f64.powi(-(meta.digits.min(6) as i32)));
        let mut drag = DragValue::new(&mut v)
            .speed(speed)
            .clamp_existing_to_range(false)
            .range(meta.lo.unwrap_or(f64::MIN)..=meta.hi.unwrap_or(f64::MAX))
            .custom_formatter(move |v, _| format!("{v:.*}", meta.digits));
        if units && !meta.units.is_empty() {
            drag = drag.suffix(format!(" {}", tr(&meta.units)));
        }
        let response = ui
            .scope(|ui| {
                if changed {
                    ui.visuals_mut().override_text_color = Some(CHANGED);
                }
                ui.add(drag)
            })
            .inner;
        if response.changed() && v != old {
            self.file.set_number(name, at, v);
        }
    }

    /// The control that suits a setting: number, list of choices, text or grid.
    fn widget(&mut self, ui: &mut egui::Ui, name: &str) {
        let Some(i) = self.file.msq.index(name) else {
            ui.weak(tr("not in this file"));
            return;
        };
        let e = &self.file.msq.entries[i];
        let (rows, cols) = (e.rows, e.cols);
        match e.value.clone() {
            Value::Text(current) => {
                let c = self.file.def.as_ref().and_then(|d| d.constants.get(name));
                let choices: Vec<String> = c
                    .filter(|c| c.class == Class::Bits)
                    .map(|c| c.options.iter().filter(|o| *o != "INVALID").cloned().collect())
                    .unwrap_or_default();
                let changed = e.changed();
                let mut new = current.clone();
                if c.is_none() {
                    // Nothing says what may be written here, so it is left alone.
                    ui.label(&current).on_hover_text(tr("Open the definition file to change this."));
                } else if choices.is_empty() {
                    // Without a list of choices, a `"word"` is edited as text.
                    ui.add(egui::TextEdit::singleline(&mut new).desired_width(180.0));
                } else {
                    let mut shown = RichText::new(tr(&current));
                    if changed {
                        shown = shown.color(CHANGED);
                    }
                    ComboBox::from_id_salt(name).selected_text(shown).width(180.0).show_ui(ui, |ui| {
                        let mut seen: Vec<&String> = vec![];
                        for o in &choices {
                            if !seen.contains(&o) {
                                ui.selectable_value(&mut new, o.clone(), tr(o));
                                seen.push(o);
                            }
                        }
                    });
                }
                if new != current {
                    self.file.set_text(name, new);
                }
            }
            Value::Numbers(n) if n.len() == 1 => self.number(ui, name, 0, true),
            Value::Numbers(n) => {
                let is_table = rows > 1 && cols > 1 && self.file.tables().iter().any(|t| t.z == name);
                if is_table {
                    if ui.button(trf("Open table ({} × {})", &[&cols, &rows])).clicked() {
                        self.selected = Item::Table(name.to_string());
                    }
                    return;
                }
                egui::CollapsingHeader::new(trf("{} values", &[&n.len()])).id_salt(name).show(ui, |ui| {
                    egui::ScrollArea::both().max_height(260.0).show(ui, |ui| {
                        egui::Grid::new(("values", name)).spacing([4.0, 3.0]).show(ui, |ui| {
                            let width = if cols > 1 { cols } else { 8 };
                            for at in 0..n.len() {
                                self.number(ui, name, at, false);
                                if (at + 1) % width == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                    });
                });
            }
        }
    }

    fn all(&mut self, ui: &mut egui::Ui) {
        let needle = self.search.to_lowercase();
        let found: Vec<String> = self
            .file
            .msq
            .entries
            .iter()
            .filter(|e| !e.name.starts_with("UNALLOCATED"))
            .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle) || e.text().is_some_and(|t| t.to_lowercase().contains(&needle)))
            .map(|e| e.name.clone())
            .collect();
        ui.weak(trf("{} of {} settings. Type in the search box on the left to narrow them.", &[&found.len(), &self.file.msq.entries.len()]));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("all").num_columns(2).striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                for name in found {
                    let label = ui.label(&name);
                    if let Some(help) = self.file.def.as_ref().and_then(|d| d.help.get(&name)) {
                        label.on_hover_text(help);
                    }
                    self.widget(ui, &name);
                    ui.end_row();
                }
            });
        });
    }

    fn info(&mut self, ui: &mut egui::Ui) -> Option<Ask> {
        let mut ask = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let m = &self.file.msq;
            egui::Grid::new("info").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
                for (k, v) in [
                    ("File", self.file.path.display().to_string()),
                    ("Firmware signature", m.signature.clone()),
                    ("Firmware", m.firmware_info.clone()),
                    ("File format", m.file_format.clone()),
                    ("Last saved by", m.author.clone()),
                    ("Saved on", m.write_date.clone()),
                    ("Project options", m.settings.join(", ")),
                ] {
                    ui.weak(tr(k));
                    ui.add(egui::Label::new(v).wrap());
                    ui.end_row();
                }
                ui.weak(tr("Definition file"));
                match &self.file.def_path {
                    Some(p) => ui.add(egui::Label::new(p.display().to_string()).wrap()),
                    None => ui.colored_label(CHANGED, tr("None found: values show under their internal names, with no limits.")),
                };
                ui.end_row();
            });
            if ui.button(tr("Choose definition file…")).clicked() {
                ask = Some(Ask::Definition);
            }
            ui.add_space(8.0);
            if !self.file.notes.is_empty() {
                ui.strong(trf("Check these ({})", &[&self.file.notes.len()]));
                for n in &self.file.notes {
                    ui.colored_label(CHANGED, format!("• {n}"));
                }
                ui.add_space(8.0);
            }
            ui.strong(tr("Tune comment"));
            // Some comments are saved as web page markup; show the words in them.
            let mut words = plain(&self.file.msq.comment);
            if ui.add(egui::TextEdit::multiline(&mut words).desired_rows(4).desired_width(520.0)).changed() {
                self.file.msq.comment = words;
            }
            ui.add_space(8.0);
            let changed = self.file.msq.changed_count();
            ui.label(trf("{} settings, {} changed since the last save.", &[&self.file.msq.entries.len(), &changed]));
            if changed > 0 {
                let names: Vec<_> = self.file.msq.entries.iter().filter(|e| e.changed()).map(|e| e.name.as_str()).collect();
                ui.add(egui::Label::new(names.join(", ")).wrap());
            }
            if ui.add_enabled(self.file.dirty(), egui::Button::new(tr("Undo all changes"))).clicked() {
                self.file.msq.revert();
            }
        });
        ask
    }

    fn has_engine_panel(&self) -> bool {
        ["reqFuel", "divider", "nCylinders", "nInjectors", "alternate"].iter().all(|n| self.file.value(n).is_some())
    }

    /// A label of fixed width, so that the controls beside it line up.
    fn label(&self, ui: &mut egui::Ui, text: &str, setting: &str) {
        ui.allocate_ui_with_layout(vec2(330.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(330.0);
            let l = ui.add(egui::Label::new(tr(text)).truncate());
            if let Some(help) = self.file.def.as_ref().and_then(|d| d.help.get(setting)) {
                l.on_hover_text(help);
            }
        });
    }

    /// The engine and injector panel that the tuning program itself provides.
    fn engine_panel(&mut self, ui: &mut egui::Ui) {
        if !self.has_engine_panel() {
            return;
        }
        let v = |f: &TuneFile, n: &str| f.value(n).unwrap_or(0.0);
        let (stored, alternate) = (v(&self.file, "reqFuel"), v(&self.file, "alternate"));
        let (divider, injectors) = (v(&self.file, "divider"), v(&self.file, "nInjectors"));
        let cylinders = v(&self.file, "nCylinders");
        let shown = reqfuel::shown(stored, alternate, divider, injectors).unwrap_or(0.0);
        ui.horizontal(|ui| {
            self.label(ui, "Required fuel", "reqFuel");
            let mut new = shown;
            let drag = DragValue::new(&mut new)
                .speed(0.1)
                .clamp_existing_to_range(false)
                .range(0.0..=200.0)
                .custom_formatter(|v, _| format!("{v:.1}"))
                .suffix(" ms");
            if ui.add(drag).changed() && new != shown {
                if let Some(s) = reqfuel::stored(new, alternate, divider, injectors) {
                    self.file.set_number("reqFuel", 0, s);
                }
            }
            ui.weak(trf("stored as {} ms", &[&format!("{stored:.1}")]));
        });
        egui::CollapsingHeader::new("Required fuel calculator").show(ui, |ui| {
            if self.calc == [0.0; 3] {
                let cc = self.file.value("enginesize").unwrap_or(0.0);
                let flow = self.file.value("staged_pri_size").unwrap_or(0.0);
                self.calc = [cc, flow, self.file.value("stoich").unwrap_or(14.7)];
            }
            let [cc, flow, afr] = &mut self.calc;
            egui::Grid::new("calc").num_columns(2).show(ui, |ui| {
                for (name, value, unit) in [("Engine size", cc, " cc"), ("Injector flow (each)", flow, " cc/min"), ("Air/fuel ratio", afr, "")] {
                    ui.label(tr(name));
                    ui.add(DragValue::new(value).range(0.0..=30_000.0).max_decimals(1).suffix(unit));
                    ui.end_row();
                }
            });
            let [cc, flow, afr] = self.calc;
            match reqfuel::required_fuel(cc, cylinders, flow, afr) {
                Some(r) => {
                    if ui.button(trf("Use {} ms", &[&format!("{r:.1}")])).clicked() {
                        if let Some(s) = reqfuel::stored(r, alternate, divider, injectors) {
                            self.file.set_number("reqFuel", 0, s);
                            self.file.set_number("enginesize", 0, cc);
                        }
                    }
                }
                None => {
                    ui.weak(tr("Enter engine size, injector flow and air/fuel ratio."));
                }
            }
        });
        let squirts = if divider > 0.0 { (cylinders / divider).round() as u32 } else { 0 };
        ui.horizontal(|ui| {
            self.label(ui, "Squirts per engine cycle", "divider");
            let mut new = squirts;
            ComboBox::from_id_salt("squirts").selected_text(squirts.to_string()).width(180.0).show_ui(ui, |ui| {
                for s in 1..=8 {
                    ui.selectable_value(&mut new, s, s.to_string());
                }
            });
            if new != squirts && new > 0 {
                self.file.set_number("divider", 0, (cylinders / f64::from(new)).floor());
            }
        });
        if let Some(why) = reqfuel::squirt_problem(cylinders as u32, squirts, alternate != 0.0) {
            ui.colored_label(CHANGED, tr(why));
        }
        for (label, name) in [
            ("Control algorithm", "algorithm"),
            ("Injector staging", "alternate"),
            ("Engine stroke", "twoStroke"),
            ("Number of cylinders", "nCylinders"),
            ("Injector port type", "injType"),
            ("Number of injectors", "nInjectors"),
            ("Engine type", "engineType"),
        ] {
            if self.file.msq.index(name).is_some() {
                ui.horizontal(|ui| {
                    self.label(ui, label, name);
                    self.widget(ui, name);
                });
            }
        }
    }

    /// Draw a dialog of the definition, and say whether it has command buttons.
    fn dialog(&mut self, ui: &mut egui::Ui, id: &str, enabled: bool, depth: u8) -> bool {
        if id == "std_injection" || id == "std_constants" {
            ui.add_enabled_ui(enabled, |ui| self.engine_panel(ui));
            return false;
        }
        let mut buttons = false;
        enum Draw {
            Field(String, Option<String>, bool),
            Panel(String, bool),
            Button(String, String),
        }
        let Some(d) = self.file.def.as_ref().and_then(|d| d.dialogs.get(id)) else { return false };
        let parts: Vec<Draw> = d
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Field { label, name, enable, visible } => self.file.holds(visible.as_deref()).then(|| {
                    Draw::Field(label.clone(), name.clone(), enabled && self.file.holds(enable.as_deref()))
                }),
                Part::Panel { id, enable, visible } => self
                    .file
                    .holds(visible.as_deref())
                    .then(|| Draw::Panel(id.clone(), enabled && self.file.holds(enable.as_deref()))),
                Part::Button { label, command, visible } => {
                    self.file.holds(visible.as_deref()).then(|| Draw::Button(label.clone(), command.clone()))
                }
            })
            .collect();
        for (n, part) in parts.into_iter().enumerate() {
            match part {
                Draw::Field(label, None, _) => {
                    let text = tr(label.trim_start_matches(['!', '#']));
                    if label.starts_with('#') {
                        ui.strong(text);
                    } else if label.starts_with('!') {
                        ui.colored_label(CHANGED, text);
                    } else {
                        ui.label(text);
                    }
                }
                Draw::Field(label, Some(name), on) => {
                    ui.push_id((id, n), |ui| {
                        ui.horizontal(|ui| {
                            self.label(ui, label.trim_start_matches(['!', '#']), &name);
                            ui.add_enabled_ui(on, |ui| self.widget(ui, &name));
                        });
                    });
                }
                Draw::Button(label, command) => {
                    buttons = true;
                    let on = self.live_buttons && is_allowed(&command);
                    if ui.add_enabled(on, egui::Button::new(tr(&label))).clicked() {
                        self.pressed = Some((label, command));
                    }
                }
                Draw::Panel(panel, on) => {
                    if depth >= 6 {
                        continue;
                    }
                    let def = self.file.def.as_ref();
                    if let Some(child) = def.and_then(|d| d.dialogs.get(&panel)) {
                        if !child.title.is_empty() {
                            ui.add_space(6.0);
                            ui.strong(tr(&child.title));
                        }
                        buttons |= ui.push_id((id, n), |ui| self.dialog(ui, &panel, on, depth + 1)).inner;
                    } else if let Some(t) = self.file.table_for(&panel) {
                        if ui.button(trf("Open table: {}", &[&tr(&t.title)])).clicked() {
                            self.selected = Item::Table(t.z.clone());
                        }
                    } else {
                        ui.push_id((id, n), |ui| {
                            ui.add_enabled_ui(on, |ui| self.curve(ui, &panel));
                        });
                    }
                }
            }
        }
        buttons
    }

    fn curve(&mut self, ui: &mut egui::Ui, id: &str) {
        let Some(c) = self.file.curves().iter().find(|c| c.id == id).cloned() else { return };
        self.plot(ui, &c);
        egui::ScrollArea::horizontal().id_salt(&c.id).show(ui, |ui| {
            egui::Grid::new(("curve", &c.id)).spacing([4.0, 4.0]).show(ui, |ui| {
                let n = self.file.numbers(&c.x).map_or(0, <[f64]>::len);
                for name in std::iter::once(&c.x).chain(&c.ys) {
                    let units = self.file.meta(name).units;
                    let title = if name == &c.x { &c.x_name } else if c.ys.len() == 1 { &c.y_name } else { name };
                    ui.label(titled(title, &units));
                    for i in 0..n {
                        self.number(ui, name, i, false);
                    }
                    ui.end_row();
                }
            });
        });
        ui.weak(tr("Drag a point up or down, or drag or double-click a number."));
        ui.add_space(8.0);
    }

    fn plot(&mut self, ui: &mut egui::Ui, c: &CurveRef) {
        let Some(xs) = self.file.numbers(&c.x).map(<[f64]>::to_vec) else { return };
        let ys: Vec<Vec<f64>> = c.ys.iter().filter_map(|y| self.file.numbers(y).map(<[f64]>::to_vec)).collect();
        let bounds = |v: &mut dyn Iterator<Item = f64>| v.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let (x0, x1) = bounds(&mut xs.iter().copied());
        let (mut y0, mut y1) = bounds(&mut ys.iter().flatten().copied());
        let pad = ((y1 - y0) * 0.1).max(1.0);
        (y0, y1) = (y0 - pad, y1 + pad);
        let width = ui.available_width().clamp(300.0, 620.0);
        let (resp, p) = ui.allocate_painter(vec2(width, 240.0), Sense::click_and_drag());
        let area = resp.rect.shrink2(vec2(40.0, 18.0));
        p.rect_filled(resp.rect, 6.0, Color32::from_rgb(14, 16, 21));
        let at = |x: f64, y: f64| {
            pos2(
                area.left() + ((x - x0) / (x1 - x0).max(1e-9)) as f32 * area.width(),
                area.bottom() - ((y - y0) / (y1 - y0)) as f32 * area.height(),
            )
        };
        let font = FontId::proportional(11.0);
        for i in 0..=4 {
            let y = y0 + (y1 - y0) * f64::from(i) / 4.0;
            let a = at(x0, y);
            p.line_segment([a, at(x1, y)], Stroke::new(1.0, Color32::from_gray(45)));
            p.text(a - vec2(5.0, 0.0), Align2::RIGHT_CENTER, axis_number(y as f32), font.clone(), Color32::from_gray(150));
        }
        for &x in &xs {
            let pos = pos2(at(x, y0).x, area.bottom() + 9.0);
            p.text(pos, Align2::CENTER_CENTER, axis_number(x as f32), font.clone(), Color32::from_gray(150));
        }
        let drag = resp.id.with("point");
        if resp.drag_started() {
            if let Some(pos) = ui.input(|i| i.pointer.press_origin()) {
                let near = ys
                    .iter()
                    .enumerate()
                    .flat_map(|(s, y)| xs.iter().zip(y).enumerate().map(move |(i, (&x, &y))| (s, i, x, y)))
                    .map(|(s, i, x, y)| (s, i, at(x, y).distance(pos)))
                    .min_by(|a, b| a.2.total_cmp(&b.2));
                if let Some((s, i, d)) = near {
                    if d < 20.0 {
                        ui.data_mut(|m| m.insert_temp(drag, (s, i, y0, y1)));
                    }
                }
            }
        }
        if resp.dragged() {
            // The scale stays as it was when the drag began.
            let held = ui.data(|m| m.get_temp::<(usize, usize, f64, f64)>(drag));
            if let (Some((s, i, lo, hi)), Some(pos)) = (held, resp.interact_pointer_pos()) {
                let v = lo + f64::from((area.bottom() - pos.y) / area.height()) * (hi - lo);
                if let Some(name) = c.ys.get(s) {
                    self.file.set_number(name, i, v);
                }
            }
        }
        if resp.drag_stopped() {
            ui.data_mut(|m| m.remove::<(usize, usize, f64, f64)>(drag));
        }
        let colours = [Color32::from_rgb(255, 140, 60), Color32::from_rgb(90, 190, 255), Color32::from_rgb(120, 220, 130)];
        for (s, y) in ys.iter().enumerate() {
            let pts: Vec<_> = xs.iter().zip(y).map(|(&x, &y)| at(x, y)).collect();
            p.add(Shape::line(pts.clone(), Stroke::new(2.0, colours[s % colours.len()])));
            for pt in pts {
                p.circle_filled(pt, 4.5, colours[s % colours.len()]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Key, Modifiers, RawInput, Rect};

    fn frame(ctx: &egui::Context, view: &mut View, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut show_3d = true;
        let mut out = ctx.run_ui(input, |ui| {
            view.show(ui, None, &mut show_3d, true);
        });
        // No renderer here: throw the font textures away on purpose.
        out.textures_delta.clear();
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    #[test]
    fn typing_in_a_table_reaches_the_saved_file() {
        let dir = std::env::temp_dir().join(format!("tunebench-view-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("projectCfg")).unwrap();
        let tune = dir.join("CurrentTune.msq");
        std::fs::write(&tune, crate::msq::SAMPLE).unwrap();
        std::fs::write(dir.join("projectCfg/mainController.ini"), crate::ecudef::SAMPLE).unwrap();
        // The project's own definition is found without being asked for.
        let file = TuneFile::open(&tune, None, &[]).unwrap();
        assert!(file.def.is_some());
        let mut view = View::new(file);
        view.selected = Item::Table("veTable1".into());
        let ctx = egui::Context::default();
        frame(&ctx, &mut view, vec![]);
        assert!(!view.file.dirty(), "showing a table must not change it");

        // Select everything, type 70, press Enter.
        frame(&ctx, &mut view, vec![key(Key::A, Modifiers::COMMAND)]);
        frame(&ctx, &mut view, vec![Event::Text("70".into())]);
        frame(&ctx, &mut view, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(view.file.numbers("veTable1").unwrap(), [70.0; 6]);
        frame(&ctx, &mut view, vec![Event::Text("+".into())]);
        assert_eq!(view.file.numbers("veTable1").unwrap(), [70.0; 6], "+ asks how much first");
        frame(&ctx, &mut view, vec![]);
        frame(&ctx, &mut view, vec![Event::Text("1".into())]);
        frame(&ctx, &mut view, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(view.file.numbers("veTable1").unwrap(), [71.0; 6]);
        frame(&ctx, &mut view, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(view.file.numbers("veTable1").unwrap(), [70.0; 6]);

        // Every other screen draws without changing anything.
        let changed = view.file.msq.changed_count();
        for item in [Item::Info, Item::All, Item::Dialog("injector".into())] {
            view.selected = item;
            frame(&ctx, &mut view, vec![]);
            frame(&ctx, &mut view, vec![]);
        }
        assert_eq!(view.file.msq.changed_count(), changed);

        view.file.save(&tune, 0).unwrap();
        assert!(!view.file.dirty());
        assert!(std::fs::read_to_string(&tune).unwrap().contains("70.0 70.0 70.0"));
        // What was there before is kept beside it.
        assert_eq!(std::fs::read_to_string(dir.join("CurrentTune.msq.bak")).unwrap(), crate::msq::SAMPLE);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
