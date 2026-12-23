//! A project folder as the original lays it out, and the window that opens one,
//! where each such folder is a single item. The rules are in MECHANICS.md under
//! "Projects".

use crate::lang::{tr, trf};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Rect, Sense, Stroke};
use std::path::{Path, PathBuf};

const SETTINGS: [&str; 2] = ["project.properties", "project.properties.bkup"];
pub const TUNE_FILE: &str = "CurrentTune.msq";

pub struct Project {
    pub dir: PathBuf,
    pub name: String,
    pub tune: PathBuf,
    pub definition: Option<PathBuf>,
    /// The serial port named in the project's settings.
    pub port: Option<String>,
}

/// An identical restore point stands for the tune only when it is bigger than this.
const SKIP_ABOVE: usize = 4096;

pub fn is_project(dir: &Path) -> bool {
    dir.is_dir() && SETTINGS.iter().any(|f| dir.join("projectCfg").join(f).exists())
}

/// The project's settings, from the backup when the first file is damaged.
fn settings(dir: &Path) -> String {
    let read = |name: &str| {
        let bytes = std::fs::read(dir.join("projectCfg").join(name)).ok()?;
        // Java writes these files as ISO-8859-1.
        Some(bytes.iter().map(|&b| b as char).collect::<String>())
    };
    let sound = |t: &String| t.len() >= 100 && t.starts_with("#Project");
    match read(SETTINGS[0]) {
        Some(t) if sound(&t) => t,
        first => read(SETTINGS[1]).filter(sound).or(first).unwrap_or_default(),
    }
}

/// One value of a Java properties file.
fn property(text: &str, key: &str) -> Option<String> {
    let line = text.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix(key)?.trim_start();
        rest.strip_prefix('=').or_else(|| rest.strip_prefix(':'))
    })?;
    let mut out = String::new();
    let mut chars = line.trim_start().chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('u') => {
                let code: String = chars.by_ref().take(4).collect();
                out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
            }
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

pub fn open(dir: &Path) -> Result<Project, String> {
    if !is_project(dir) {
        return Err(trf("No valid project found in: {}", &[&dir.display()]));
    }
    let text = settings(dir);
    let tune = dir.join(TUNE_FILE);
    if !tune.is_file() {
        return Err(trf("The project has no tune file: {}", &[&tune.display()]));
    }
    let definition = dir
        .join("projectCfg")
        .join(property(&text, "ecuConfigFile").unwrap_or_else(|| "mainController.ini".into()));
    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Project {
        dir: dir.to_path_buf(),
        name: property(&text, "projectName").unwrap_or(folder),
        tune,
        definition: definition.is_file().then_some(definition),
        port: property(&text, "commPort"),
    })
}

impl Project {
    /// Keep the tune, as it is on disk now, under `restorePoints`, unless the
    /// newest copy there already is the same.
    pub fn restore_point(&self, stamp: &str) -> std::io::Result<()> {
        let tune = std::fs::read(&self.tune)?;
        let folder = self.dir.join("restorePoints");
        std::fs::create_dir_all(&folder)?;
        let prefix = self.name.replace(['/', '\\'], "_");
        let newest = std::fs::read_dir(&folder)?
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.starts_with(&prefix) && name.to_lowercase().ends_with(".msq")
            })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .max();
        if let Some((_, last)) = newest {
            if tune.len() > SKIP_ABOVE && std::fs::read(last)? == tune {
                return Ok(());
            }
        }
        // Two copies can fall within one second; neither may replace the other.
        let mut target = folder.join(format!("{prefix}_{stamp}.msq"));
        let mut n = 1;
        while target.exists() {
            n += 1;
            target = folder.join(format!("{prefix}_{stamp}_{n}.msq"));
        }
        std::fs::write(target, tune)
    }
}

/// The time as restore points are named: `2026-12-22_14.05.09`, local time.
pub fn stamp(seconds_since_1970: u64) -> String {
    let local = seconds_since_1970.saturating_add_signed(utc_offset(seconds_since_1970));
    let [year, month, day, hour, minute, second] = crate::msq::calendar(local);
    format!("{year}-{month:02}-{day:02}_{hour:02}.{minute:02}.{second:02}")
}

#[cfg(unix)]
fn utc_offset(seconds_since_1970: u64) -> i64 {
    let time = seconds_since_1970 as libc::time_t;
    // SAFETY: both pointers are to values that live through the call, and an
    // all-zero `tm` is a valid one to be written over.
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut parts).is_null() {
            0
        } else {
            i64::from(parts.tm_gmtoff as i32)
        }
    }
}

#[cfg(not(unix))]
fn utc_offset(_: u64) -> i64 {
    0
}

/// Where the folder of the last opened project is remembered.
/// Where TuneBench keeps what it remembers between runs.
pub fn settings_folder() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("tunebench"))
}

fn memory() -> Option<PathBuf> {
    Some(settings_folder()?.join("last-project"))
}

/// The project that was opened last, if it is still there.
pub fn last() -> Option<PathBuf> {
    let text = std::fs::read_to_string(memory()?).ok()?;
    Some(PathBuf::from(text.trim())).filter(|dir| is_project(dir))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_else(|| "/".into(), PathBuf::from)
}

/// Where the Open Project window starts.
pub fn start_folder() -> PathBuf {
    let last = memory().and_then(|f| std::fs::read_to_string(f).ok());
    let beside = last.and_then(|p| Path::new(p.trim()).parent().map(Path::to_path_buf)).filter(|p| p.is_dir());
    let usual = home().join("TunerStudioProjects");
    beside.unwrap_or_else(|| if usual.is_dir() { usual } else { home() })
}

pub fn remember(dir: &Path) {
    let Some(file) = memory() else { return };
    // Losing this only means the window starts somewhere else.
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, dir.to_string_lossy().as_bytes());
}

/// The folders to walk into, and the projects, each by name. Hidden folders
/// are left out.
fn listing(folder: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    all.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    let (projects, folders) = all.into_iter().partition(|p| is_project(p));
    (folders, projects)
}

pub struct Chooser {
    folder: PathBuf,
    /// What is typed or picked in "File Name".
    name: String,
    folders: Vec<PathBuf>,
    projects: Vec<PathBuf>,
    problem: Option<String>,
}

pub enum Choice {
    Stay,
    Cancel,
    Open(PathBuf),
}

/// A folder, or a project: a folder with a little gauge on it.
fn icon(p: &egui::Painter, at: Rect, project: bool) {
    let tan = if project { Color32::from_rgb(96, 150, 220) } else { Color32::from_rgb(214, 176, 96) };
    let body = Rect::from_min_max(pos2(at.left(), at.top() + at.height() * 0.22), at.max - vec2(0.0, 1.0));
    p.rect_filled(Rect::from_min_size(pos2(at.left(), at.top() + 1.0), vec2(at.width() * 0.45, at.height() * 0.3)), 1.0, tan);
    p.rect_filled(body, 2.0, tan);
    if project {
        let c = body.center() + vec2(2.0, 1.0);
        let r = at.height() * 0.32;
        p.circle(c, r, Color32::from_gray(235), Stroke::new(1.0, Color32::from_gray(70)));
        p.line_segment([c, c + vec2(r * 0.55, -r * 0.55)], Stroke::new(1.5, Color32::from_rgb(210, 40, 40)));
    }
}

fn entry(ui: &mut egui::Ui, path: &Path, project: bool, selected: bool) -> egui::Response {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (rect, resp) = ui.allocate_exact_size(vec2(190.0, 22.0), Sense::click());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if selected {
        p.rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
    } else if resp.hovered() {
        p.rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    icon(&p, Rect::from_min_size(rect.min + vec2(3.0, 3.0), vec2(19.0, 16.0)), project);
    let ink = ui.visuals().widgets.inactive.fg_stroke.color;
    p.text(rect.left_center() + vec2(27.0, 0.0), Align2::LEFT_CENTER, &name, FontId::proportional(13.0), ink);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    resp
}

impl Chooser {
    pub fn new(folder: PathBuf) -> Chooser {
        let mut chooser = Chooser { folder, name: String::new(), folders: vec![], projects: vec![], problem: None };
        (chooser.folders, chooser.projects) = listing(&chooser.folder);
        chooser
    }

    fn go(&mut self, folder: PathBuf) {
        *self = Chooser::new(folder);
    }

    /// What "Select" does with the text in "File Name".
    fn select(&mut self) -> Choice {
        let target = self.folder.join(self.name.trim());
        if is_project(&target) {
            return Choice::Open(target);
        }
        self.problem = Some(trf("No valid project found in: {}", &[&target.display()]));
        Choice::Stay
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Choice {
        let mut choice = Choice::Stay;
        let mut open = true;
        let mut enter = None;
        let mut go = None;
        egui::Window::new(tr("Open Project"))
            .id(egui::Id::unique("open project"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(600.0);
                crate::theme::outline_buttons(ui);
                ui.horizontal(|ui| {
                    ui.label(tr("Look In:"));
                    let shown = self.folder.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
                    egui::ComboBox::from_id_salt("look in").width(380.0).selected_text(shown).show_ui(ui, |ui| {
                        for above in self.folder.ancestors() {
                            if ui.selectable_label(above == self.folder, above.display().to_string()).clicked() {
                                go = Some(above.to_path_buf());
                            }
                        }
                    });
                    if ui.button("⬆").on_hover_text(tr("Up one level")).clicked() {
                        go = self.folder.parent().map(Path::to_path_buf);
                    }
                    if ui.button("🏠").on_hover_text(tr("Home folder")).clicked() {
                        go = Some(home());
                    }
                });
                egui::Frame::new()
                    .fill(ui.visuals().extreme_bg_color)
                    .stroke(Stroke::new(1.0, Color32::from_gray(80)))
                    .inner_margin(4.0)
                    .show(ui, |ui| {
                        const ROWS: usize = 5;
                        ui.set_min_size(vec2(590.0, ROWS as f32 * 24.0));
                        egui::ScrollArea::horizontal().auto_shrink([false, false]).max_height(ROWS as f32 * 24.0).show(ui, |ui| {
                            // Filled column by column, folders before projects.
                            let all: Vec<(&PathBuf, bool)> = self
                                .folders
                                .iter()
                                .map(|p| (p, false))
                                .chain(self.projects.iter().map(|p| (p, true)))
                                .collect();
                            let rows = all.len().clamp(1, ROWS);
                            ui.horizontal_top(|ui| {
                                for column in all.chunks(rows) {
                                    ui.vertical(|ui| {
                                        for &(path, project) in column {
                                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                            let resp = entry(ui, path, project, self.name == name);
                                            if resp.clicked() {
                                                self.name = name;
                                                self.problem = None;
                                            }
                                            if resp.double_clicked() {
                                                if project {
                                                    enter = Some(path.clone());
                                                } else {
                                                    go = Some(path.clone());
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                        });
                    });
                let mut entered = false;
                egui::Grid::new("open project fields").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(tr("File Name:"));
                    let field = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(440.0));
                    entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.end_row();
                    ui.label(tr("Files of Type:"));
                    // There is one kind to choose from, as in the original.
                    egui::ComboBox::from_id_salt("kind").width(440.0).selected_text(tr("Tuning projects")).show_ui(ui, |ui| {
                        let _ = ui.selectable_label(true, tr("Tuning projects"));
                    });
                    ui.end_row();
                });
                if let Some(why) = &self.problem {
                    ui.colored_label(Color32::from_rgb(240, 100, 90), why);
                }
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let button = |text| egui::Button::new(text).min_size(vec2(80.0, 24.0));
                        if ui.add(button(tr("Cancel"))).clicked() {
                            choice = Choice::Cancel;
                        }
                        if ui.add(button(tr("Select"))).clicked() || entered {
                            choice = self.select();
                        }
                    });
                });
            });
        if let Some(dir) = enter {
            return Choice::Open(dir);
        }
        if let Some(folder) = go {
            self.go(folder);
        }
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            return Choice::Cancel;
        }
        choice
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tunebench-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_with_project_settings_is_one_project() {
        let root = folder("list");
        for name in ["zeta", ".hidden", "My Bike/projectCfg", "old/projectCfg", "alpha"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        std::fs::write(root.join("My Bike/projectCfg/project.properties"), "x").unwrap();
        std::fs::write(root.join("old/projectCfg/project.properties.bkup"), "x").unwrap();
        let (folders, projects) = listing(&root);
        assert_eq!(folders, [root.join("alpha"), root.join("zeta")]);
        assert_eq!(projects, [root.join("My Bike"), root.join("old")]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opening_takes_the_tune_and_the_named_definition() {
        let dir = folder("open");
        std::fs::create_dir_all(dir.join("projectCfg")).unwrap();
        let header = format!("#Project Attributes.\n#{}\n", "-".repeat(100));
        std::fs::write(dir.join("projectCfg/project.properties.bkup"), format!("{header}projectName=Fa\\u0142co\necuConfigFile=my.ini\n")).unwrap();
        std::fs::write(dir.join("projectCfg/project.properties"), "damaged").unwrap();
        assert!(open(&dir).is_err(), "there is no tune yet");
        std::fs::write(dir.join(TUNE_FILE), "as it was").unwrap();
        std::fs::write(dir.join("projectCfg/my.ini"), "").unwrap();
        let project = open(&dir).unwrap();
        assert_eq!(project.name, "Fałco");
        assert_eq!(project.definition, Some(dir.join("projectCfg/my.ini")));

        let copies = || {
            let mut names: Vec<String> = std::fs::read_dir(dir.join("restorePoints"))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        // A copy of an unchanged tune is not repeated, and none is overwritten.
        let tune = "as it was\n".repeat(500);
        std::fs::write(&project.tune, &tune).unwrap();
        project.restore_point("one").unwrap();
        project.restore_point("two").unwrap();
        assert_eq!(copies(), ["Fa\u{142}co_one.msq"]);
        std::fs::write(&project.tune, "changed").unwrap();
        project.restore_point("one").unwrap();
        assert_eq!(copies(), ["Fa\u{142}co_one.msq", "Fa\u{142}co_one_2.msq"]);
        assert_eq!(std::fs::read_to_string(dir.join("restorePoints/Fa\u{142}co_one.msq")).unwrap(), tune);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
