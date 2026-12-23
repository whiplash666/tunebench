//! Window layout, menus and the glue between the screens.

use crate::autolink::{self, AutoLink};
use crate::autotune::AutoTune;
use crate::channels::{Ch, ALL};
use crate::datalog::{Log, Recorder, Viewer};
use crate::dialogs::Dialog;
use crate::ecu::{self, Board, Job, Link};
use crate::flash::{self, Page, Plan};
use crate::trigger::{Capture, FullLog, FULL_ROWS};
use crate::msqview::{self, Ask, Item, View};
use crate::project::{self, Choice, Chooser, Project};
use crate::rusefi::Definition;
use crate::sim::{Flags, Sim};
use crate::surface::View3d;
use crate::table::{axis_number, Editor, Spec};
use crate::tune::{Table, TableId, Tune};
use crate::tunefile::{self, TuneFile};
use crate::ecudef::{GaugeDef, Num};
use crate::gauges::{self, Dial, Light};
use crate::lang::{self, tr, trf};
use crate::theme;
use eframe::egui::{
    self, vec2, Align, Color32, Key, KeyboardShortcut, Layout, Modifiers, Rect, RichText, Sense,
    ViewportCommand,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "autotune_screen.rs"]
mod autotune_screen;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    AutoTune,
    Logs,
    /// The open `.msq` file.
    Msq,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    Open,
    Save,
    ExportCsv,
    ImportCsv,
    OpenLog,
    SaveLog,
    SaveTrigger,
    SaveFull,
    Definition,
    /// The definition file that explains the open `.msq`.
    MsqDefinition,
}

/// Something that would throw away unsaved changes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Discard {
    New,
    Open,
    CloseMsq,
    OpenProject,
    Quit,
}

enum Flashing {
    /// Waiting for the engine computer's pages.
    Reading(Vec<Page>),
    /// Waiting for the person to agree to these changes.
    Confirm(Box<Plan>),
    Writing,
}

const PRACTICE_AXES: (&str, &str) = ("Engine speed (rpm)", "kPa");

const DEFAULT_GAUGES: [Ch; 8] = [Ch::Rpm, Ch::Clt, Ch::Tps, Ch::Map, Ch::Afr, Ch::Batt, Ch::Dwell, Ch::Advance];

struct Shot {
    path: PathBuf,
    frames: u32,
    image: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    requested: bool,
}

pub struct App {
    pub sim: Sim,
    pub tune: Tune,
    /// What the engine computer keeps through a restart.
    burned: Tune,
    /// What is in the tune file.
    saved: Tune,
    path: Option<PathBuf>,
    connected: bool,
    /// A real engine computer, when one is being read.
    link: Option<Link>,
    /// Waiting to go online with the open project's engine computer.
    auto: AutoLink,
    /// Why the last try to reach the engine computer did not work.
    link_problem: Option<String>,
    /// The serial ports offered in the connect window, and the chosen one.
    pub ports: Vec<String>,
    pub port_choice: String,
    /// Which kind of real engine computer is chosen in the connect window.
    pub use_rusefi: bool,
    /// The chosen rusEFI definition file and its name, or why it was refused.
    pub definition: Option<Result<(String, Arc<Definition>), String>>,
    /// The open `.msq` tune file and its screens.
    msq: Option<Box<View>>,
    /// The project folder that file belongs to, when it was opened as one.
    project: Option<Project>,
    /// The "Open Project" window, while it is showing.
    browse: Option<Chooser>,
    /// What the window's title bar was last set to.
    title: String,
    /// Where a definition file was last chosen from.
    definition_folder: Option<PathBuf>,
    tab: Tab,
    /// The table window that is open, if any.
    table_open: Option<TableId>,
    show_3d: bool,
    editors: [Editor; 3],
    view3d: View3d,
    tuner: AutoTune,
    /// The load axis of the open file's fuel table, when the person chose it.
    tune_load: Option<autotune_screen::Load>,
    rec: Recorder,
    viewer: Viewer,
    opened_log: Option<(String, Log)>,
    /// Gauges the person changed; the others follow the definition file.
    slots: [Option<Ch>; 8],
    /// Where each needle points, and when it was last moved.
    needles: [Option<f32>; 8],
    needles_at: f64,
    /// The definition of the rusEFI being read.
    linked: Option<Arc<Definition>>,
    /// How far a burn to the real engine computer has got.
    flash: Option<Flashing>,
    /// The trigger logger's data, and whether it is running.
    teeth: Option<Capture>,
    teeth_on: bool,
    /// Record every channel of the definition alongside the ordinary log.
    want_full: bool,
    full: FullLog,
    /// Start and stop the log by itself above this engine speed.
    auto_log: bool,
    auto_log_rpm: f32,
    /// The log now running was started that way.
    auto_started: bool,
    /// The person has accepted the risk of tests for this connection.
    tests_armed: bool,
    /// A test waiting for that yes: its label and message.
    test_asked: Option<(String, Vec<u8>)>,
    /// What is typed in the search box of the menu bar.
    search: String,
    pub dialog: Option<Dialog>,
    message: Option<(String, Instant)>,
    picking: Option<(FileAction, Receiver<Option<PathBuf>>)>,
    quit_confirmed: bool,
    last_tick: Instant,
    shot: Option<Shot>,
}

fn editor_index(id: TableId) -> usize {
    match id {
        TableId::Ve => 0,
        TableId::Spark => 1,
        TableId::Afr => 2,
    }
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        screenshot: Option<PathBuf>,
        view: Option<String>,
        port: Option<String>,
        ini: Option<PathBuf>,
        msq: Option<PathBuf>,
        folder: Option<PathBuf>,
    ) -> Self {
        theme::apply(ctx);
        let tune = Tune::default();
        let mut app = App {
            sim: Sim::default(),
            burned: tune.clone(),
            saved: tune.clone(),
            tune,
            path: None,
            connected: true,
            link: None,
            auto: AutoLink::default(),
            link_problem: None,
            ports: vec![],
            port_choice: String::new(),
            use_rusefi: false,
            definition: None,
            msq: None,
            project: None,
            browse: None,
            title: String::new(),
            definition_folder: None,
            tab: Tab::Dashboard,
            table_open: None,
            show_3d: true,
            editors: [
                Editor::new(TableId::Ve.spec()),
                Editor::new(TableId::Spark.spec()),
                Editor::new(TableId::Afr.spec()),
            ],
            view3d: View3d::default(),
            tuner: AutoTune::default(),
            tune_load: None,
            rec: Recorder::default(),
            viewer: Viewer::default(),
            opened_log: None,
            slots: [None; 8],
            needles: [None; 8],
            needles_at: 0.0,
            linked: None,
            flash: None,
            teeth: None,
            teeth_on: false,
            want_full: false,
            full: FullLog::default(),
            auto_log: false,
            auto_log_rpm: 500.0,
            auto_started: false,
            tests_armed: false,
            test_asked: None,
            search: String::new(),
            dialog: None,
            message: None,
            picking: None,
            quit_confirmed: false,
            last_tick: Instant::now(),
            shot: screenshot.map(|path| Shot { path, frames: 0, image: Default::default(), requested: false }),
        };
        if app.shot.is_some() {
            app.prepare_shot(view.as_deref().unwrap_or("dashboard"));
        }
        // Started with nothing to open: go back to the last project, as the
        // original does.
        let nothing_asked = view.is_none() && port.is_none() && ini.is_none() && msq.is_none();
        let folder = folder.or_else(|| {
            let reopen = nothing_asked && app.shot.is_none() && !cfg!(test);
            reopen.then(project::last).flatten()
        });
        if view.as_deref() == Some("open-project") {
            let beside = folder.as_deref().and_then(Path::parent).map(Path::to_path_buf);
            app.browse = Some(Chooser::new(beside.unwrap_or_else(project::start_folder)));
        } else if let Some(dir) = &folder {
            app.open_project(dir);
            if let Some(v) = view.as_deref() {
                app.show_msq_view(v);
            }
        } else if let Some(tune) = &msq {
            app.open_msq(tune, ini.as_deref());
            if let Some(v) = view.as_deref() {
                app.show_msq_view(v);
            }
        } else if let Some(path) = ini {
            app.use_rusefi = true;
            app.load_definition(&path);
        }
        if let Some(p) = port {
            app.connect_real(&p);
        }
        app
    }

    /// Give a screenshot something to show: run the practice engine for a while.
    fn prepare_shot(&mut self, view: &str) {
        let seconds = match view {
            "autotune" => {
                self.tuner.begin(&self.tune.ve, false);
                600
            }
            "log" => {
                self.rec.start("TuneBench practice engine");
                30
            }
            _ => 40,
        };
        for _ in 0..seconds * 50 {
            self.advance(0.02);
        }
        self.table_open = match view {
            "ve" => Some(TableId::Ve),
            "spark" => Some(TableId::Spark),
            "afr" => Some(TableId::Afr),
            _ => None,
        };
        self.tab = match view {
            "autotune" => Tab::AutoTune,
            "log" => Tab::Logs,
            _ => Tab::Dashboard,
        };
        self.dialog = match view {
            "constants" => Some(Dialog::Constants),
            "warmup" => Some(Dialog::Warmup),
            "connect" => {
                self.ports = vec!["/dev/ttyACM0".into()];
                self.port_choice = self.ports[0].clone();
                Some(Dialog::RealEngine)
            }
            "connect-rusefi" => {
                self.ports = vec!["/dev/ttyACM0".into()];
                self.port_choice = self.ports[0].clone();
                self.use_rusefi = true;
                Some(Dialog::RealEngine)
            }
            _ => None,
        };
    }

    /// Open a tune file, and say whether it could be.
    pub fn open_msq(&mut self, path: &Path, definition: Option<&Path>) -> bool {
        let mut folders = tunefile::definition_folders();
        if let Some(d) = &self.definition_folder {
            folders.insert(0, d.clone());
        }
        match TuneFile::open(path, definition, &folders) {
            Ok(file) => {
                let what = match (&file.def, file.notes.len()) {
                    (None, _) => tr(" No definition file was found for it.").to_string(),
                    (_, 0) => String::new(),
                    (_, n) => trf(" {} things to check.", &[&n]),
                };
                self.say(trf("Opened {}.{}", &[&file.name(), &what]));
                self.tuner.reset();
                self.tuner.locked.clear();
                self.tune_load = None;
                self.tune = self.saved.clone();
                self.table_open = None;
                self.dialog = None;
                self.msq = Some(Box::new(View::new(file)));
                self.end_project();
                self.adopt_definition_filters();
                self.tab = Tab::Msq;
                true
            }
            Err(e) => {
                self.say(e);
                false
            }
        }
    }

    /// Open a whole project folder: its tune, its definition and, for the live
    /// link, the kind of engine computer they are for.
    fn open_project(&mut self, dir: &Path) {
        let found = match project::open(dir) {
            Ok(p) => p,
            Err(e) => return self.say(e),
        };
        if !self.open_msq(&found.tune, found.definition.as_deref()) {
            return;
        }
        let signature = self.msq.as_ref().map_or_else(String::new, |v| v.file.msq.signature.to_lowercase());
        if signature.contains("speeduino") {
            self.use_rusefi = false;
        } else if let Some(ini) = found.definition.as_deref().filter(|_| signature.contains("rusefi")) {
            self.use_rusefi = true;
            self.load_definition(ini);
        }
        self.definition_folder = found.definition.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        if self.shot.is_none() && !cfg!(test) {
            project::remember(&found.dir);
        }
        self.say(trf("Opened project {}.", &[&found.name]));
        self.project = Some(found);
        // Only kinds of engine computer that can be read are waited for.
        let readable = signature.contains("speeduino")
            || (signature.contains("rusefi") && matches!(self.definition, Some(Ok(_))));
        if readable {
            if self.link.is_some() {
                self.drop_link();
            }
            self.auto.start();
            self.link_problem = None;
            self.connected = false;
        }
        // As the original does, a project opens on the gauges.
        self.tab = Tab::Dashboard;
    }

    /// Which part of a `.msq` a screenshot shows.
    fn show_msq_view(&mut self, view: &str) {
        let other_tab = match view {
            "autotune" => Some(Tab::AutoTune),
            "dashboard" => Some(Tab::Dashboard),
            "log" => Some(Tab::Logs),
            _ => None,
        };
        if let Some(tab) = other_tab {
            self.tab = tab;
            return;
        }
        let Some(v) = &mut self.msq else { return };
        // A project opens on the gauges; a part of the file is on its own tab.
        self.tab = Tab::Msq;
        match view {
            "info" => v.selected = Item::Info,
            "all" => v.selected = Item::All,
            "ve" => v.select_main(0),
            "spark" => v.select_main(1),
            "afr" => v.select_main(2),
            other => {
                if let Some(id) = other.strip_prefix("page:") {
                    v.selected = Item::Dialog(id.to_string());
                } else if let Some(id) = other.strip_prefix("curve:") {
                    v.selected = Item::Curve(id.to_string());
                }
            }
        }
    }

    /// Keep the open project's tune among its restore points.
    fn restore_point(&self) -> std::io::Result<()> {
        // A screenshot run leaves the project folder alone.
        let Some(project) = self.project.as_ref().filter(|_| self.shot.is_none()) else { return Ok(()) };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        project.restore_point(&project::stamp(now))
    }

    /// Leave the open project, if any.
    fn end_project(&mut self) {
        if let Err(e) = self.restore_point() {
            self.say(trf("Could not keep a restore point: {}", &[&e]));
        }
        self.project = None;
        // With nothing to wait for, the practice engine comes back.
        if self.auto.armed() {
            self.auto.stop();
            self.connected = true;
        }
    }

    fn close_msq(&mut self) {
        self.msq = None;
        self.end_project();
        if self.tuner.read_only {
            self.tuner.reset();
        }
        self.adopt_definition_filters();
        if self.tab == Tab::Msq {
            self.tab = Tab::Dashboard;
        }
    }

    fn save_msq(&mut self, path: &Path) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let in_project = self.project.as_ref().is_some_and(|p| p.tune == path);
        // Without the copy, the only old version would be the `.bak`.
        if in_project {
            if let Err(e) = self.restore_point() {
                return self.say(trf("Could not save: {}", &[&e]));
            }
        }
        let Some(v) = &mut self.msq else { return };
        match v.file.save(path, now) {
            Ok(()) => {
                self.say(trf("Saved {}", &[&path.display()]));
                if let Some(Err(e)) = in_project.then(|| self.restore_point()) {
                    self.say(trf("Could not keep a restore point: {}", &[&e]));
                }
                // A saved file has not reached the engine computer yet.
                if self.can_flash() {
                    self.ask_flash();
                } else if self.linked.is_some() || self.auto.armed() {
                    self.say("Saved to the file only: the engine computer is not connected.");
                }
            }
            Err(e) => self.say(e),
        }
    }

    /// Move the engine, the log and auto-tune forward in time.
    fn advance(&mut self, dt: f32) {
        if self.link.is_some() {
            self.read_real(dt);
            if self.link.is_some() && self.tuner.running && self.tuner.read_only {
                if self.online() {
                    self.tune_file(dt);
                } else {
                    self.tuner.interrupt();
                }
            }
            return;
        }
        if !self.connected {
            return;
        }
        self.sim.step(dt, &self.tune);
        self.rec.step(dt, &self.sim.now);
        if !self.tuner.read_only {
            self.tuner.step(dt, &mut self.tune.ve, &self.sim.now, &self.sim.flags);
        }
    }

    /// Are live values available, from either engine?
    fn online(&self) -> bool {
        self.link.as_ref().map_or(self.connected, Link::fresh)
    }

    /// Is the practice engine the one in use? Only it can be changed.
    fn practice(&self) -> bool {
        self.link.is_none() && self.connected
    }

    pub fn list_ports(&mut self) {
        self.ports = ecu::ports();
        if !self.ports.contains(&self.port_choice) {
            self.port_choice = self.ports.first().cloned().unwrap_or_default();
        }
    }

    pub fn load_definition(&mut self, path: &Path) {
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.definition = Some(Definition::load(path).map(|d| (name, Arc::new(d))));
    }

    pub fn connect_real(&mut self, port: &str) {
        let board = match (self.use_rusefi, &self.definition) {
            (false, _) => Board::Speeduino,
            (true, Some(Ok((_, d)))) => Board::Rusefi(d.clone()),
            (true, Some(Err(why))) => return self.say(why.clone()),
            (true, None) => return self.say("Choose the rusEFI definition file first."),
        };
        self.rec.stop();
        self.stop_tuning();
        self.sim.flags = Flags::default();
        self.linked = match &board {
            Board::Rusefi(d) => Some(d.clone()),
            Board::Speeduino => None,
        };
        self.link = Some(Link::open(port, board, self.tune.settings.squirts));
        self.say(trf("Connecting to {}…", &[&port]));
    }

    /// Connect by itself when the project's engine computer can be reached.
    fn go_online_when_ready(&mut self) {
        if self.link.is_some() || !self.auto.due() {
            return;
        }
        let remembered = autolink::last_port();
        let named = self.project.as_ref().and_then(|p| p.port.clone());
        let all = ecu::ports();
        if let Some(port) = self.auto.choose(&all, &ecu::usb_ports(), [remembered.as_deref(), named.as_deref()]) {
            self.port_choice = port.clone();
            self.connect_real(&port);
        }
    }

    /// The person going offline: stay that way until asked again.
    fn disconnect_real(&mut self) {
        self.auto.stop();
        self.drop_link();
    }

    fn drop_link(&mut self) {
        self.teeth_on = false;
        (self.tests_armed, self.test_asked) = (false, None);
        if matches!(self.flash.take(), Some(Flashing::Writing)) {
            self.say("The link was lost while burning. Read the settings again before starting the engine.");
        }
        self.stop_tuning();
        self.link = None;
        self.linked = None;
        self.rec.stop();
        self.sim = Sim::default();
        // A project stays offline rather than showing made-up readings.
        self.connected = self.project.is_none();
    }

    fn read_real(&mut self, dt: f32) {
        while let Some(event) = self.link.as_mut().and_then(Link::next_event) {
            match event {
                ecu::Event::Connected(who) => {
                    if let Some(link) = self.link.as_ref().filter(|_| self.shot.is_none() && !cfg!(test)) {
                        autolink::remember_port(&link.port);
                    }
                    self.link_problem = None;
                    self.say(if self.linked.is_some() {
                        trf("Connected to {}.", &[&who])
                    } else {
                        trf("Connected to {}. Reading only.", &[&who])
                    });
                }
                ecu::Event::Data(values) => (self.sim.now, self.sim.flags) = *values,
                ecu::Event::Pages(pages) => self.pages_read(pages),
                ecu::Event::Teeth(data) => {
                    if let Some(c) = self.teeth.as_mut().filter(|_| self.teeth_on) {
                        c.add(&data);
                    }
                }
                ecu::Event::Full(values) => {
                    if self.rec.active && self.full.rows.len() < FULL_ROWS {
                        self.full.rows.push((self.rec.clock(), values));
                    }
                }
                ecu::Event::Commanded(done) => match done {
                    Ok(()) => self.say("Command sent."),
                    Err(why) => self.say(why),
                },
                ecu::Event::Burned(done) => {
                    self.flash = None;
                    match done {
                        Ok(()) => self.say("Burned: the engine computer will keep these settings."),
                        Err(why) => self.say(why),
                    }
                }
                ecu::Event::Failed(why) => return self.link_failed(why, true),
                ecu::Event::Unopened(why) => return self.link_failed(why, false),
            }
        }
        if self.online() {
            self.rec.step(dt, &self.sim.now);
        }
        self.auto_log_step();
    }

    fn auto_log_step(&mut self) {
        if !self.auto_log || !self.online() {
            return;
        }
        let rpm = self.sim.now.get(Ch::Rpm);
        if !self.rec.active && rpm >= self.auto_log_rpm {
            // Never throw away a recording nobody has saved.
            if !self.rec.unsaved {
                self.toggle_log();
                self.auto_started = self.rec.active;
            }
        } else if self.rec.active && self.auto_started && rpm < self.auto_log_rpm * 0.8 {
            self.toggle_log();
            self.keep_auto_log();
        }
    }

    /// Save a log that stopped by itself, so that the next one can start.
    fn keep_auto_log(&mut self) {
        let Some(project) = &self.project else { return };
        let folder = project.dir.join("DataLogs");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let file = folder.join(format!("auto_{}.msl", project::stamp(now)));
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&file, self.rec.log.to_msl()))
            .and_then(|()| match self.full.rows.is_empty() {
                true => Ok(()),
                false => std::fs::write(file.with_extension("full.msl"), self.full.to_msl()),
            });
        match written {
            Ok(()) => {
                self.rec.unsaved = false;
                self.say(trf("Saved {}", &[&file.display()]));
            }
            Err(e) => self.say(trf("Could not save: {}", &[&e])),
        }
    }

    fn link_failed(&mut self, why: String, opened: bool) {
        if let Some(link) = &self.link {
            self.auto.failed(&link.port, opened);
        }
        let burning = matches!(self.flash, Some(Flashing::Writing));
        self.drop_link();
        self.connected = false;
        let why = if burning {
            tr("The link was lost while burning. Read the settings again before starting the engine.").to_string()
        } else {
            why
        };
        self.link_problem = Some(why.clone());
        self.say(why);
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((tr(&text.into()).to_string(), Instant::now()));
    }

    fn dirty(&self) -> bool {
        match &self.msq {
            Some(v) => v.file.dirty(),
            None => self.tune != self.saved,
        }
    }

    /// Is there a tune open and a rusEFI answering to burn it to?
    fn can_flash(&self) -> bool {
        self.msq.is_some() && self.linked.is_some() && self.link.as_ref().is_some_and(Link::fresh) && self.flash.is_none()
    }

    /// First step of a burn: read what the engine computer holds now.
    fn ask_flash(&mut self) {
        let (Some(v), Some(link)) = (&self.msq, &self.link) else { return };
        let ours = v.file.msq.signature.trim();
        let defined = v.file.def.as_ref().is_some_and(|d| d.signatures.iter().any(|s| s.trim() == ours));
        if link.signature.as_deref() != Some(ours) || !defined {
            return self.say("The tune, its definition file and the engine computer must carry the same signature.");
        }
        match flash::pages(&v.file) {
            Ok(pages) => {
                if link.send(Job::ReadPages(pages.clone())) {
                    self.flash = Some(Flashing::Reading(pages));
                }
            }
            Err(why) => self.say(why),
        }
    }

    fn pages_read(&mut self, read: Result<Vec<Vec<u8>>, String>) {
        let Some(Flashing::Reading(pages)) = self.flash.take() else { return };
        let Some(v) = &self.msq else { return };
        match read.and_then(|before| flash::plan(&v.file, pages, before)) {
            Ok(plan) if plan.changes.is_empty() => self.say("The engine computer already holds these values."),
            Ok(plan) => self.flash = Some(Flashing::Confirm(Box::new(plan))),
            Err(why) => self.say(why),
        }
    }

    /// The person agreed: keep what the engine computer holds, then burn.
    fn start_burn(&mut self, plan: Box<Plan>) {
        let Some(v) = &self.msq else { return };
        // The tune may have been edited while the question was showing.
        let current = match flash::plan(&v.file, plan.pages.clone(), plan.before.clone()) {
            Ok(current) => current,
            Err(why) => return self.say(why),
        };
        if current != *plan {
            self.flash = Some(Flashing::Confirm(Box::new(current)));
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let folder = match &self.project {
            Some(p) => p.dir.clone(),
            None => v.file.path.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
        .join("restorePoints");
        let file = folder.join(format!("ECU_before_burn_{}.msq", project::stamp(now)));
        let kept = flash::backup(&v.file, &plan, "TuneBench", &crate::msq::date_text(now)).and_then(|bytes| {
            std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::write(&file, bytes))
                // The exact bytes too, should they ever be needed.
                .and_then(|()| std::fs::write(file.with_extension("pages"), plan.before.concat()))
                .map_err(|e| e.to_string())
        });
        if let Err(e) = kept {
            return self.say(trf("Could not keep a copy of the engine computer's settings, so nothing was burned: {}", &[&e]));
        }
        if self.link.as_ref().is_some_and(|l| l.send(Job::Burn(plan))) {
            self.flash = Some(Flashing::Writing);
        }
    }

    /// The window that goes with a burn.
    fn flash_window(&mut self, ctx: &egui::Context) {
        let Some(step) = &self.flash else { return };
        let (mut go, mut cancel) = (false, false);
        egui::Modal::new(egui::Id::unique("flash")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(tr("Burn to the engine computer"));
            match step {
                Flashing::Reading(_) => {
                    ui.label(tr("Reading the engine computer's settings…"));
                    cancel = ui.button(tr("Cancel")).clicked();
                }
                Flashing::Writing => {
                    ui.label(tr("Writing. Do not switch off or unplug anything."));
                    ui.spinner();
                }
                Flashing::Confirm(plan) => {
                    ui.label(trf("Settings that differ from the engine computer: {}", &[&plan.changes.len()]));
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for line in &plan.changes {
                            ui.monospace(line);
                        }
                    });
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 190, 60),
                        tr("A wrong tune can damage the engine. Burn only with the engine stopped."),
                    );
                    ui.label(tr("The present settings are first saved in the restorePoints folder."));
                    ui.horizontal(|ui| {
                        go = ui.button(tr("Burn")).clicked();
                        cancel = ui.button(tr("Cancel")).clicked();
                    });
                }
            }
        });
        if cancel {
            self.flash = None;
        } else if go {
            if let Some(Flashing::Confirm(plan)) = self.flash.take() {
                self.start_burn(plan);
            }
        }
    }

    /// Is a rusEFI of the open tune's own firmware answering?
    fn tests_possible(&self) -> bool {
        let (Some(v), Some(link)) = (&self.msq, &self.link) else { return false };
        self.linked.is_some() && link.fresh() && self.flash.is_none() && link.signature.as_deref() == Some(v.file.msq.signature.trim())
    }

    /// A test or stimulator button was pressed.
    fn press(&mut self, label: String, command: &str) {
        if !self.tests_possible() || !msqview::is_allowed(command) {
            return;
        }
        let Some(bytes) = self.msq.as_ref().and_then(|v| v.file.def.as_ref()).and_then(|d| d.commands.get(command)) else {
            return self.say("This definition file has no message for that button.");
        };
        // Nothing but the firmware's test messages.
        if bytes.first() != Some(&b'Z') {
            return;
        }
        let bytes = bytes.clone();
        if msqview::is_stop(command) {
            self.send_command(bytes, false);
        } else if self.tests_armed {
            self.send_command(bytes, true);
        } else {
            self.test_asked = Some((label, bytes));
        }
    }

    fn send_command(&mut self, bytes: Vec<u8>, still: bool) {
        if !self.link.as_ref().is_some_and(|l| l.send(Job::Command { bytes, still })) {
            self.say("Connect to the engine computer first.");
        }
    }

    fn test_window(&mut self, ctx: &egui::Context) {
        let Some((label, _)) = &self.test_asked else { return };
        let (mut go, mut cancel) = (false, false);
        egui::Modal::new(egui::Id::unique("tests")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tr(label));
            ui.colored_label(
                egui::Color32::from_rgb(255, 190, 60),
                tr("Tests really fire injectors and coils and run the pump and starter. This can start a fire or move the vehicle."),
            );
            ui.label(tr("Neutral gear, no spilt fuel or vapour, spark plugs fitted or earthed, hands clear."));
            ui.label(tr("After this yes, test buttons act at once until you disconnect."));
            ui.horizontal(|ui| {
                go = ui.button(tr("I accept the risk")).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if cancel {
            self.test_asked = None;
        } else if go {
            if let Some((_, bytes)) = self.test_asked.take() {
                self.tests_armed = true;
                self.send_command(bytes, true);
            }
        }
    }

    /// Burning belongs to the practice engine; a `.msq` is only a file.
    fn unburned(&self) -> bool {
        self.msq.is_none() && self.tune != self.burned
    }

    fn burn(&mut self) {
        if self.link.is_some() {
            self.say("The real engine is read only: nothing is sent to it.");
        } else if !self.connected {
            self.say("Connect to the engine computer before burning.");
        } else {
            self.burned = self.tune.clone();
            self.say("Burned: the engine computer will keep these settings.");
        }
    }

    fn replace_tune(&mut self, t: Tune, path: Option<PathBuf>) {
        self.tune = t.clone();
        self.saved = t;
        self.path = path;
        self.close_msq();
        for e in &mut self.editors {
            e.forget_history();
        }
        self.tuner.reset();
    }

    /// Run `what` now, or ask first if unsaved changes would be lost.
    pub fn request_discard(&mut self, ctx: &egui::Context, what: Discard) {
        if self.dirty() {
            self.dialog = Some(Dialog::Unsaved(what));
        } else {
            self.discard(ctx, what);
        }
    }

    pub fn discard(&mut self, ctx: &egui::Context, what: Discard) {
        match what {
            Discard::New => {
                self.replace_tune(Tune::default(), None);
                self.say("Started a new tune.");
            }
            Discard::Open => self.pick(ctx, FileAction::Open),
            Discard::CloseMsq => self.close_msq(),
            Discard::OpenProject => self.browse = Some(Chooser::new(project::start_folder())),
            Discard::Quit => {
                self.quit_confirmed = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    pub fn save(&mut self, ctx: &egui::Context, ask_name: bool) {
        if let Some(path) = self.msq.as_ref().map(|v| v.file.path.clone()) {
            return if ask_name { self.pick(ctx, FileAction::Save) } else { self.save_msq(&path) };
        }
        match self.path.clone() {
            Some(p) if !ask_name => self.write_tune(&p),
            _ => self.pick(ctx, FileAction::Save),
        }
    }

    fn write_tune(&mut self, path: &Path) {
        let mut t = self.tune.clone();
        t.name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(t.name);
        match std::fs::write(path, t.to_json()) {
            Ok(()) => {
                self.tune.name = t.name.clone();
                self.burned.name = t.name.clone();
                self.saved = t;
                self.path = Some(path.to_path_buf());
                self.say(trf("Saved {}", &[&path.display()]));
            }
            Err(e) => self.say(trf("Could not save: {}", &[&e])),
        }
    }

    /// Open the system file window on another thread so the gauges keep moving.
    pub fn pick(&mut self, ctx: &egui::Context, action: FileAction) {
        if self.picking.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let name = self.tune.name.clone();
        let msq_name = self.msq.as_ref().map(|v| v.file.name());
        let project = self.project.as_ref().map(|p| p.dir.clone());
        std::thread::spawn(move || {
            let mut d = rfd::FileDialog::new();
            if let Some(dir) = project {
                let logs = matches!(action, FileAction::OpenLog | FileAction::SaveLog | FileAction::SaveTrigger | FileAction::SaveFull);
                let inside = if logs { dir.join("DataLogs") } else { dir };
                if inside.is_dir() {
                    d = d.set_directory(inside);
                }
            }
            let open_d = |d: rfd::FileDialog| {
                d.add_filter(tr("Tune files"), &["msq", "MSQ", "tune"])
                    .add_filter(tr("MegaSquirt / rusEFI / Speeduino tune (.msq)"), &["msq", "MSQ"])
                    .add_filter(tr("Practice engine tune (.tune)"), &["tune"])
            };
            let csv = |d: rfd::FileDialog| d.add_filter(tr("Spreadsheet (CSV)"), &["csv"]);
            let log = |d: rfd::FileDialog| d.add_filter("Datalog", &["msl", "txt"]);
            let path = match action {
                FileAction::Open => open_d(d).pick_file(),
                FileAction::Save => match msq_name {
                    Some(n) => d.add_filter(tr("Tune file (.msq)"), &["msq"]).set_file_name(n).save_file(),
                    None => d.add_filter(tr("Tune file"), &["tune"]).set_file_name(format!("{name}.tune")).save_file(),
                },
                FileAction::MsqDefinition => d.add_filter(tr("ECU definition"), &["ini"]).pick_file(),
                FileAction::ExportCsv => csv(d).set_file_name("table.csv").save_file(),
                FileAction::ImportCsv => csv(d).pick_file(),
                FileAction::OpenLog => log(d).pick_file(),
                FileAction::SaveLog => log(d).set_file_name("datalog.msl").save_file(),
                FileAction::SaveFull => log(d).set_file_name("datalog_full.msl").save_file(),
                FileAction::SaveTrigger => csv(d).set_file_name("trigger.csv").save_file(),
                FileAction::Definition => d.add_filter(tr("rusEFI definition"), &["ini"]).pick_file(),
            };
            let _ = tx.send(path);
            ctx.request_repaint();
        });
        self.picking = Some((action, rx));
    }

    fn poll_picker(&mut self) {
        let Some((action, rx)) = &self.picking else { return };
        let action = *action;
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Some(path)) => {
                self.picking = None;
                self.file_chosen(action, &path);
            }
            _ => self.picking = None,
        }
    }

    fn current_table(&self) -> TableId {
        self.table_open.unwrap_or(TableId::Ve)
    }

    /// The table in front of the person: its name, values, axis names and limits.
    fn shown_table(&self) -> Option<(String, Table, (String, String), Spec)> {
        match &self.msq {
            Some(v) if self.tab == Tab::Msq => {
                let o = v.open_table()?;
                Some((o.info.title, o.table, (o.x_title, o.y_title), o.spec))
            }
            Some(_) => None,
            None => {
                let id = self.table_open?;
                let names = ("rpm".to_string(), "kPa".to_string());
                Some((id.title().to_string(), self.tune.table(id).clone(), names, id.spec()))
            }
        }
    }

    fn file_chosen(&mut self, action: FileAction, path: &Path) {
        match action {
            FileAction::Definition => self.load_definition(path),
            FileAction::MsqDefinition => {
                self.definition_folder = path.parent().map(Path::to_path_buf);
                // Another definition can change what the numbers mean.
                if self.tuner.read_only {
                    self.tuner.reset();
                }
                let result = self.msq.as_mut().map(|v| v.file.use_definition(path));
                match result {
                    Some(Ok(())) => {
                        self.adopt_definition_filters();
                        self.say("Definition loaded.");
                    }
                    Some(Err(e)) => self.say(e),
                    None => {}
                }
            }
            FileAction::Open if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("msq")) => {
                self.open_msq(path, None);
            }
            FileAction::Open => match std::fs::read_to_string(path)
                .map_err(|e| trf("Could not open the file: {}", &[&e]))
                .and_then(|s| Tune::from_json(&s))
            {
                Ok(t) => {
                    self.replace_tune(t, Some(path.to_path_buf()));
                    self.say(trf("Opened {}. Burn to make it permanent.", &[&path.display()]));
                }
                Err(e) => self.say(e),
            },
            FileAction::Save if self.msq.is_some() => self.save_msq(path),
            FileAction::Save => self.write_tune(path),
            FileAction::ExportCsv => {
                let Some((title, table, names, spec)) = self.shown_table() else { return };
                match std::fs::write(path, table_to_csv(&table, names, &spec)) {
                    Ok(()) => self.say(trf("Exported the {}.", &[&tr(&title)])),
                    Err(e) => self.say(trf("Could not export: {}", &[&e])),
                }
            }
            FileAction::ImportCsv => {
                let Some((title, mut table, _, spec)) = self.shown_table() else { return };
                let result = std::fs::read_to_string(path)
                    .map_err(|e| trf("Could not open the file: {}", &[&e]))
                    .and_then(|s| table_from_csv(&table, &spec, &s));
                match result {
                    Ok(z) => {
                        table.z = z;
                        if let Some(v) = &mut self.msq {
                            if let Item::Table(name) = v.selected.clone() {
                                v.store(&name, &table);
                            }
                        } else {
                            let id = self.current_table();
                            self.editors[editor_index(id)].remember(self.tune.table(id));
                            self.tune.table_mut(id).z = table.z;
                        }
                        self.say(trf("Imported into the {}.", &[&tr(&title)]));
                    }
                    Err(e) => self.say(e),
                }
            }
            FileAction::OpenLog => match Log::load(path) {
                Ok(log) => {
                    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    self.opened_log = Some((name, log));
                    self.viewer.reset_view();
                    self.tab = Tab::Logs;
                }
                Err(e) => self.say(e),
            },
            FileAction::SaveFull => match std::fs::write(path, self.full.to_msl()) {
                Ok(()) => self.say(trf("Saved {}", &[&path.display()])),
                Err(e) => self.say(trf("Could not save: {}", &[&e])),
            },
            FileAction::SaveTrigger => {
                let text = self.teeth.as_ref().map_or_else(String::new, Capture::to_csv);
                match std::fs::write(path, text) {
                    Ok(()) => self.say(trf("Saved {}", &[&path.display()])),
                    Err(e) => self.say(trf("Could not save: {}", &[&e])),
                }
            }
            FileAction::SaveLog => {
                let text = match &self.opened_log {
                    Some((_, l)) => l.to_msl(),
                    None => self.rec.log.to_msl(),
                };
                match std::fs::write(path, text) {
                    Ok(()) => {
                        if self.opened_log.is_none() {
                            self.rec.unsaved = false;
                        }
                        self.say(trf("Saved the log to {}", &[&path.display()]));
                    }
                    Err(e) => self.say(trf("Could not save the log: {}", &[&e])),
                }
            }
        }
    }

    fn toggle_log(&mut self) {
        self.auto_started = false;
        if self.rec.active {
            self.rec.stop();
            self.send_log_job(Job::FullLog(false));
            self.say("Logging stopped. Open the Log viewer to look at it or save it.");
        } else if !self.online() {
            self.say("Connect before starting a log.");
        } else {
            if self.rec.unsaved {
                self.say("Started a new log (the previous unsaved one was replaced).");
            }
            let source = self.link.as_ref().and_then(|l| l.signature.clone());
            self.rec.start(source.as_deref().unwrap_or("TuneBench practice engine"));
            self.opened_log = None;
            self.viewer.reset_view();
            self.full = FullLog::default();
            if let Some(def) = self.linked.as_ref().filter(|_| self.want_full) {
                self.full = FullLog {
                    source: self.rec.log.source.clone(),
                    captured: self.rec.log.captured.clone(),
                    names: def.log_names.clone(),
                    units: def.log_units.clone(),
                    ..FullLog::default()
                };
                self.send_log_job(Job::FullLog(true));
            }
        }
    }

    fn send_log_job(&self, job: Job) {
        if let Some(link) = &self.link {
            link.send(job);
        }
    }

    fn add_mark(&mut self) {
        if self.rec.active {
            self.rec.log.marks.push(self.rec.log.rows.len());
            self.full.marks.push(self.full.rows.len());
            self.say(trf("Mark {} set.", &[&self.rec.log.marks.len()]));
        }
    }

    fn start_teeth(&mut self, which: usize) {
        let Some(def) = self.linked.as_ref().and_then(|d| d.loggers.get(which)) else { return };
        self.teeth = Some(Capture::new(def.clone()));
        self.teeth_on = true;
        self.send_log_job(Job::Logger(Some(which)));
    }

    fn set_connected(&mut self, on: bool) {
        self.auto.stop();
        if self.link.is_some() {
            self.disconnect_real();
        }
        self.connected = on;
        if !on {
            self.rec.stop();
            self.stop_tuning();
        }
    }

    fn menus(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("File"), |ui| {
                if ui.button(tr("Open Project…")).clicked() {
                    self.request_discard(&ctx, Discard::OpenProject);
                }
                ui.separator();
                if ui.button(tr("New tune")).clicked() {
                    self.request_discard(&ctx, Discard::New);
                }
                if ui.button(tr("Open tune…   Ctrl+O")).clicked() {
                    self.request_discard(&ctx, Discard::Open);
                }
                if ui.button(tr("Save tune   Ctrl+S")).clicked() {
                    self.save(&ctx, false);
                }
                if ui.button(tr("Save tune as…")).clicked() {
                    self.save(&ctx, true);
                }
                if self.msq.is_some() && ui.add_enabled(self.can_flash(), egui::Button::new(tr("Burn to the engine computer…   Ctrl+B"))).clicked() {
                    self.ask_flash();
                }
                let close = if self.project.is_some() { "Close the project" } else { "Close the .msq file" };
                if self.msq.is_some() && ui.button(tr(close)).clicked() {
                    self.request_discard(&ctx, Discard::CloseMsq);
                }
                ui.separator();
                let table = self.shown_table().is_some();
                if ui.add_enabled(table, egui::Button::new(tr("Export open table as CSV…"))).clicked() {
                    self.pick(&ctx, FileAction::ExportCsv);
                }
                if ui.add_enabled(table, egui::Button::new(tr("Import CSV into open table…"))).clicked() {
                    self.pick(&ctx, FileAction::ImportCsv);
                }
                ui.separator();
                if ui.button(tr("Exit")).clicked() {
                    self.request_discard(&ctx, Discard::Quit);
                }
            });
            ui.menu_button(tr("Options"), |ui| {
                ui.checkbox(&mut self.show_3d, tr("Show 3D view beside tables"));
                if ui.button(tr("Reset gauge cluster")).clicked() {
                    self.slots = [None; 8];
                }
                ui.separator();
                ui.label("Język / Language");
                for (polish, name) in [(true, "Polski"), (false, "English")] {
                    if ui.radio(lang::polish() == polish, name).clicked() {
                        lang::set_polish(polish);
                    }
                }
            });
            ui.menu_button(tr("Data Logging"), |ui| {
                if ui.button(tr(if self.rec.active { "Stop log   F5" } else { "Start log   F5" })).clicked() {
                    self.toggle_log();
                }
                if ui.button(tr("Save log…")).clicked() {
                    self.pick(&ctx, FileAction::SaveLog);
                }
                if ui.button(tr("Open log…")).clicked() {
                    self.pick(&ctx, FileAction::OpenLog);
                }
            });
            ui.menu_button(tr("Communications"), |ui| {
                if self.link.is_some() {
                    if ui.button(tr("Disconnect from the real engine")).clicked() {
                        self.disconnect_real();
                    }
                } else {
                    if ui.button(tr("Connect to a real engine…")).clicked() {
                        self.list_ports();
                        self.dialog = Some(Dialog::RealEngine);
                    }
                    ui.separator();
                    let label = if self.connected { "Practice engine: go offline" } else { "Practice engine: connect" };
                    if ui.button(tr(label)).clicked() {
                        self.set_connected(!self.connected);
                    }
                }
                if ui.add_enabled(self.practice() && self.unburned(), egui::Button::new(tr("Burn   Ctrl+B"))).clicked() {
                    self.burn();
                }
                if ui
                    .add_enabled(self.practice(), egui::Button::new(tr("Restart practice engine (drops unburned changes)")))
                    .clicked()
                {
                    self.restart_ecu();
                }
            });
            ui.menu_button(tr("Tools"), |ui| {
                if self.msq.is_some() && ui.button(tr("Tune file (.msq)")).clicked() {
                    self.tab = Tab::Msq;
                }
                if ui.button(tr("Tune Analyze Live (auto-tune)")).clicked() {
                    self.tab = Tab::AutoTune;
                }
                if ui.button(tr("Log viewer")).clicked() {
                    self.tab = Tab::Logs;
                }
            });
            ui.menu_button(tr("Help"), |ui| {
                if ui.button(tr("How to use")).clicked() {
                    self.dialog = Some(Dialog::Help);
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.search_box(ui));
        });
    }

    /// Search settings and tables by name.
    fn search_box(&mut self, ui: &mut egui::Ui) {
        let edit = egui::TextEdit::singleline(&mut self.search).hint_text(tr("Search")).desired_width(160.0).align(egui::Align2::LEFT_CENTER);
        let resp = ui.add(edit);
        if let Some(v) = &mut self.msq {
            if resp.changed() {
                v.search(&self.search);
                self.tab = Tab::Msq;
            }
            return;
        }
        const PLACES: [(&str, Result<TableId, Dialog>); 11] = [
            ("VE table", Ok(TableId::Ve)),
            ("Ignition advance table", Ok(TableId::Spark)),
            ("AFR target table", Ok(TableId::Afr)),
            ("Engine constants", Err(Dialog::Constants)),
            ("Cooling fan", Err(Dialog::Fan)),
            ("O2 sensor correction", Err(Dialog::Ego)),
            ("Rev limiter", Err(Dialog::Limiter)),
            ("Cranking pulse width", Err(Dialog::Cranking)),
            ("Warmup enrichment", Err(Dialog::Warmup)),
            ("Idle speed target", Err(Dialog::Idle)),
            ("Acceleration enrichment", Err(Dialog::Accel)),
        ];
        let needle = self.search.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        let mut chosen = None;
        egui::Popup::from_response(&resp).open(true).show(|ui| {
            let mut any = false;
            for (name, place) in PLACES.iter().filter(|p| [p.0, tr(p.0)].iter().any(|n| n.to_lowercase().contains(&needle))) {
                any = true;
                if ui.button(tr(name)).clicked() {
                    chosen = Some(*place);
                }
            }
            if !any {
                ui.weak(tr("Nothing by that name."));
            }
        });
        if let Some(place) = chosen {
            match place {
                Ok(table) => self.table_open = Some(table),
                Err(dialog) => self.dialog = Some(dialog),
            }
            self.search.clear();
        }
    }

    fn restart_ecu(&mut self) {
        self.tune = self.burned.clone();
        self.sim = Sim::default();
        self.tuner.reset();
        for e in &mut self.editors {
            e.forget_history();
        }
        self.say("Restarted with the last burned settings.");
    }

    /// The second menu row: everything stored on the engine computer.
    fn settings_menus(&mut self, ui: &mut egui::Ui) {
        if let Some(v) = &mut self.msq {
            // The firmware's own menus, as long as its tune is open.
            let before = v.selected.clone();
            v.menus(ui);
            if v.selected != before {
                self.tab = Tab::Msq;
            }
            return;
        }
        let names = ["Setup", "Fuel", "Ignition", "Cranking", "Idle", "Advanced", "View"].map(String::from);
        let mut dialog = None;
        let mut table = None;
        theme::button_row(ui, &names, |at, ui| {
            let mut to_dialog = |ui: &mut egui::Ui, name: &str, d: Dialog| {
                if ui.button(tr(name)).clicked() {
                    dialog = Some(d);
                    ui.close();
                }
            };
            let mut to_table = |ui: &mut egui::Ui, name: &str, t: TableId| {
                if ui.button(tr(name)).clicked() {
                    table = Some(t);
                    ui.close();
                }
            };
            match at {
                0 => {
                    to_dialog(ui, "Engine constants…", Dialog::Constants);
                    to_dialog(ui, "Cooling fan…", Dialog::Fan);
                }
                1 => {
                    to_table(ui, "VE table", TableId::Ve);
                    to_table(ui, "AFR target table", TableId::Afr);
                    to_dialog(ui, "O2 sensor correction…", Dialog::Ego);
                }
                2 => {
                    to_table(ui, "Ignition advance table", TableId::Spark);
                    to_dialog(ui, "Rev limiter…", Dialog::Limiter);
                }
                3 => {
                    to_dialog(ui, "Cranking pulse width…", Dialog::Cranking);
                    to_dialog(ui, "Warmup enrichment…", Dialog::Warmup);
                }
                4 => to_dialog(ui, "Idle speed target…", Dialog::Idle),
                5 => to_dialog(ui, "Acceleration enrichment…", Dialog::Accel),
                _ => {
                    to_table(ui, "VE table", TableId::Ve);
                    to_table(ui, "Ignition advance table", TableId::Spark);
                    to_table(ui, "AFR target table", TableId::Afr);
                }
            }
        });
        if dialog.is_some() {
            self.dialog = dialog;
        }
        if table.is_some() {
            self.table_open = table;
        }
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut tabs = vec![
                (Tab::Dashboard, "Gauge Cluster".to_string()),
                (Tab::Logs, "Graphing & Logging".to_string()),
                (Tab::AutoTune, "Tune Analyze Live".to_string()),
            ];
            if let Some(v) = &self.msq {
                let star = if v.file.dirty() { " *" } else { "" };
                tabs.push((Tab::Msq, trf("Tune File: {}{}", &[&v.file.name(), &star])));
            }
            for (tab, name) in tabs {
                if theme::tab(ui, &name, self.tab == tab).clicked() {
                    self.tab = tab;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tip = tr("Save tune   Ctrl+S");
                if theme::save_button(ui, self.dirty()).on_hover_text(tip).clicked() {
                    let ctx = ui.ctx().clone();
                    self.save(&ctx, false);
                }
            });
        });
    }

    /// The bar along the bottom of the window.
    fn status(&mut self, ui: &mut egui::Ui) {
        let on = self.online();
        ui.horizontal(|ui| {
            // The last message, or else which tune is loaded.
            let recent = self.message.as_ref().filter(|m| m.1.elapsed() < Duration::from_secs(8));
            let (text, colour) = match recent {
                Some((text, _)) => (text.clone(), Color32::from_rgb(255, 215, 120)),
                None => {
                    let star = tr(if self.dirty() { " (unsaved)" } else { "" });
                    let file = || self.msq.as_ref().map_or_else(|| self.tune.name.clone(), |v| v.file.name());
                    let name = self.project.as_ref().map_or_else(file, |p| p.name.clone());
                    (trf("{} Ready{}", &[&tr(&name), &star]), theme::TEXT)
                }
            };
            ui.allocate_ui_with_layout(vec2(330.0, 22.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(330.0);
                ui.add(egui::Label::new(RichText::new(text).color(colour)).truncate());
            });
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let plug = theme::connection_button(ui, on);
                let tip = match &self.link {
                    Some(l) if on => trf(
                        "Online: {}. Click to disconnect.",
                        &[&l.signature.as_deref().unwrap_or(tr("engine computer"))],
                    ),
                    Some(_) => tr("Connecting… Click to stop.").into(),
                    None if on => tr("Online (practice engine). Click to go offline.").into(),
                    None if self.project.is_some() => {
                        tr("Offline. Click to connect to the engine computer.").into()
                    }
                    None => tr("Offline. Click to connect the practice engine.").into(),
                };
                if plug.on_hover_text(tip).clicked() {
                    let connected = self.link.is_some() || self.connected;
                    if !connected && self.project.is_some() {
                        self.auto.start();
                        self.link_problem = None;
                        self.say("Waiting for the engine computer: plug in the cable or the Bluetooth adapter.");
                        self.go_online_when_ready();
                    } else {
                        self.set_connected(!connected);
                    }
                }
                if self.rec.active {
                    ui.label(trf("Logging {} s", &[&format!("{:.0}", self.rec.log.duration())]));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.engine_controls(ui));
            });
        });
    }

    /// The practice engine's ignition and pedal, or what is being read.
    fn engine_controls(&mut self, ui: &mut egui::Ui) {
        if let Some(link) = &self.link {
            let port = link.port.clone();
            if self.linked.is_some() {
                ui.label(trf("Real engine on {}.", &[&port]));
                if self.msq.is_some() && ui.add_enabled(self.can_flash(), egui::Button::new(tr("Burn to ECU…"))).clicked() {
                    self.ask_flash();
                }
            } else {
                ui.label(trf("Real engine on {}: read only, nothing is sent to it.", &[&port]));
            }
            if ui.button(tr("Disconnect")).clicked() {
                self.disconnect_real();
            }
            return;
        }
        if self.auto.armed() && !self.connected {
            // The reason has more room here than in the message box.
            let waiting = tr("Waiting for the engine computer: plug in the cable or the Bluetooth adapter.");
            ui.add(egui::Label::new(self.link_problem.as_deref().unwrap_or(waiting)).truncate());
            return;
        }
        let practice = self.practice();
        ui.weak(tr(if self.msq.is_some() { "Practice engine (not your .msq):" } else { "Practice engine:" }));
        let mut key = self.sim.key_on;
        if ui.add_enabled(practice, egui::Checkbox::new(&mut key, tr("Ignition on"))).changed() {
            self.sim.set_key(key);
        }
        ui.add_enabled(practice, egui::Checkbox::new(&mut self.sim.auto_drive, tr("Drive for me")));
        ui.label(tr("Throttle"));
        let mut pedal = if self.sim.auto_drive { self.sim.pedal.round() } else { self.sim.pedal };
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(60.0, 200.0);
        let slider = egui::Slider::new(&mut pedal, 0.0..=100.0).suffix(" %").fixed_decimals(0);
        if ui.add_enabled(practice, slider).changed() {
            self.sim.auto_drive = false;
            self.sim.pedal = pedal;
        }
    }

    /// The gauge in position `i`, and the value to put on it.
    fn gauge(&self, i: usize) -> (Dial, Option<f32>) {
        let online = self.online();
        let of = |ch: Ch| (Dial::of(ch), online.then(|| self.sim.now.get(ch)));
        if let Some(ch) = self.slots[i] {
            return of(ch);
        }
        let front = self.linked.as_ref().map(|d| &d.front).or_else(|| self.msq.as_ref()?.file.def.as_ref());
        let Some(g) = front.and_then(|d| d.gauges.get(&d.front_gauges[i])) else { return of(DEFAULT_GAUGES[i]) };
        let file = self.msq.as_ref().map(|v| &v.file);
        let (dial, ch, scale) = dial_from(g, file);
        (dial, ch.filter(|_| online).map(|ch| self.sim.now.get(ch) * scale))
    }

    /// The indicator lights under the gauges.
    fn indicator_lights(&self) -> Vec<Light> {
        let on = self.online();
        let f = &self.sim.flags;
        let linked = self.linked.as_ref().map(|d| &d.front);
        let front = linked.or_else(|| self.msq.as_ref()?.file.def.as_ref()).filter(|d| !d.indicators.is_empty());
        let mut lights: Vec<Light> = match front {
            Some(def) => def
                .indicators
                .iter()
                .enumerate()
                .map(|(i, light)| {
                    // Only a connected definition's own lights have a state.
                    let known = on && linked.is_some() && i < 128 && f.lamps_known & (1 << i) != 0;
                    let lit = known && f.lamps_lit & (1 << i) != 0;
                    let text = if lit { &light.on } else { &light.off };
                    // A worked-out text such as `{ Fuel cut: … }` keeps its heading.
                    let text = text.trim_start_matches('{').split(':').next().unwrap_or("").trim().to_string();
                    let [off_back, off_ink, on_back, on_ink] = &light.colours;
                    let (back, ink) = if lit { (on_back, on_ink) } else { (off_back, off_ink) };
                    Light { text, colours: known.then(|| (gauges::named(back), gauges::named(ink))) }
                })
                .collect(),
            None => {
                let state = |lit: bool| on.then_some(lit);
                let burn = if self.msq.is_some() { ("Saved", "Unsaved changes") } else { ("Burned", "Not Burned") };
                let changed = if self.msq.is_some() { self.dirty() } else { self.unburned() };
                vec![
                    Light::simple(state(changed), burn.0, burn.1, "yellow"),
                    Light::simple(state(f.running), "Not Running", "Running", "green"),
                    Light::simple(state(f.cranking), "Not Cranking", "Cranking", "yellow"),
                    Light::simple(state(f.warmup), "Warmup OFF", "Warmup ON", "yellow"),
                    Light::simple(state(f.accel), "Accel OFF", "Accel ON", "yellow"),
                    Light::simple(state(f.closed_loop), "O2 Open Loop", "O2 Closed Loop", "green"),
                    Light::simple(state(f.fan), "Fan OFF", "Fan ON", "green"),
                    Light::simple(state(f.rev_limit), "Rev Limit OFF", "Rev Limit ON", "red"),
                    Light::simple(state(f.knock), "No Knock", "Knock", "red"),
                ]
            }
        };
        lights.push(Light::simple(on.then_some(self.rec.active), "Data Logging", "Data Logging", "green"));
        let connection = if self.link.is_some() { "Read Only" } else { "Practice Engine" };
        lights.push(Light::simple(on.then_some(true), "Not Connected", connection, "yellow"));
        lights
    }

    fn dashboard(&mut self, ui: &mut egui::Ui) {
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        ui.painter().rect_filled(area, 0.0, theme::DESK);
        let lights = self.indicator_lights();
        let height = gauges::lights_height(lights.len(), area.height()).min(area.height() * 0.4);
        let (dials, strip) = area.split_top_bottom_at_y(area.bottom() - height - 2.0);
        let online = self.online();
        gauges::lights(&ui.painter().with_clip_rect(strip), strip.shrink2(vec2(2.0, 1.0)), &lights, online);

        let cell = vec2(dials.width() / 4.0, dials.height() / 2.0);
        let time = ui.input(|i| i.time);
        let since = time - std::mem::replace(&mut self.needles_at, time);
        for i in 0..self.slots.len() {
            let rect = Rect::from_min_size(dials.min + vec2((i % 4) as f32 * cell.x, (i / 4) as f32 * cell.y), cell).shrink(2.0);
            let (dial, value) = self.gauge(i);
            let target = value.filter(|v| online && v.is_finite());
            self.needles[i] = target.map(|t| gauges::smooth(self.needles[i], t, since));
            gauges::draw(ui.painter(), rect, &dial, value, self.needles[i], online);
            let resp = ui.interact(rect, ui.scope_id().with(("gauge", i)), Sense::click());
            resp.clone().on_hover_text(trf("{} · right-click to change", &[&tr(&dial.title)]));
            resp.context_menu(|ui| {
                ui.label(tr("Show on this gauge:"));
                for c in ALL {
                    if ui.selectable_label(self.slots[i] == Some(c), tr(c.spec().name)).clicked() {
                        self.slots[i] = Some(c);
                        ui.close();
                    }
                }
            });
        }
        if !online {
            // Nothing connected: the whole cluster is shaded.
            ui.painter().rect_filled(area, 0.0, Color32::from_rgba_unmultiplied(64, 64, 64, 160));
            let text = tr(if self.link.is_some() { "Connecting…" } else { "Not Connected" });
            let font = egui::FontId::proportional(28.0);
            let galley = ui.painter().layout_no_wrap(text.to_string(), font, Color32::from_rgb(18, 16, 34));
            let size = galley.size() + vec2(14.0, 18.0);
            let back = Rect::from_min_size(egui::pos2(dials.center().x - size.x / 2.0, area.top() + area.height() / 12.0), size);
            ui.painter().rect_filled(back, 1.0, Color32::from_rgba_unmultiplied(210, 210, 210, 239));
            ui.painter().galley(back.center() - galley.size() / 2.0, galley, Color32::BLACK);
        }
    }

    fn live_point(&self) -> Option<(f32, f32)> {
        (self.online() && self.sim.flags.running).then(|| (self.sim.now.get(Ch::Rpm), self.sim.now.get(Ch::Map)))
    }

    /// Tables open in their own window over whatever tab is showing.
    fn table_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.table_open else { return };
        let live = self.live_point();
        let keys = self.dialog.is_none();
        let screen = ctx.content_rect().size();
        let size = vec2((screen.x - 60.0).min(1500.0), (screen.y - 190.0).min(900.0));
        let mut open = true;
        let mut close = false;
        egui::Window::new(tr(id.title()))
            .id(egui::Id::unique("table"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - (size + vec2(14.0, 50.0)) / 2.0)
            .show(ctx, |ui| {
                ui.set_width(size.x);
                let editor = &mut self.editors[editor_index(id)];
                editor.toolbar(ui, self.tune.table_mut(id));
                ui.add_space(2.0);
                let h = size.y - 80.0;
                let grid_w = if self.show_3d { size.x * 0.66 } else { size.x };
                ui.horizontal(|ui| {
                    ui.allocate_ui(vec2(grid_w, h), |ui| {
                        ui.set_min_size(vec2(grid_w, h));
                        editor.grid(ui, self.tune.table_mut(id), PRACTICE_AXES, live, keys);
                    });
                    if self.show_3d {
                        let w = ui.available_width();
                        ui.allocate_ui(vec2(w, h), |ui| {
                            ui.set_min_size(vec2(w, h));
                            self.view3d.show(ui, self.tune.table(id), ("rpm", "kPa"), editor.selection(), live);
                        });
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.toggle_value(&mut self.show_3d, tr("3D View"));
                    ui.separator();
                    if self.link.is_some() {
                        ui.colored_label(Color32::from_rgb(255, 190, 60), "Not the engine's own table");
                        ui.separator();
                    }
                    if let Some((rpm, load)) = live {
                        let t = self.tune.table(id);
                        ui.label(trf(
                            "{} rpm, {} kPa → {} {}   ·   AFR {} (target {})",
                            &[
                                &format!("{rpm:.0}"),
                                &format!("{load:.0}"),
                                &format!("{:.1}", t.lookup(rpm, load)),
                                &tr(id.units()),
                                &format!("{:.1}", self.sim.now.get(Ch::Afr)),
                                &format!("{:.1}", self.sim.now.get(Ch::AfrTarget)),
                            ],
                        ));
                    } else {
                        ui.label(tr("Engine not running."));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(tr("Close")).clicked() {
                            close = true;
                        }
                        if ui.add_enabled(self.practice() && self.unburned(), egui::Button::new(tr("Burn"))).clicked() {
                            self.burn();
                        }
                    });
                });
            });
        if close || !open {
            self.table_open = None;
        }
    }

    /// The engine's (rpm, kPa) on a `.msq` table, only from a real engine and
    /// only when the table's axes are those two.
    fn msq_live_point(&self) -> Option<(f32, f32)> {
        self.link.as_ref()?;
        let o = self.msq.as_ref()?.open_table()?;
        let load = o.info.y_name.to_ascii_lowercase();
        let map_axis = (load.contains("load") || load.contains("map")) && o.y_title.contains("kPa");
        let rising = |a: &[f32]| a.windows(2).all(|w| w[0] < w[1]);
        (o.info.x_name.to_ascii_lowercase().contains("rpm") && map_axis && rising(&o.table.x) && rising(&o.table.y))
            .then(|| self.live_point())
            .flatten()
    }

    fn msq_screen(&mut self, ui: &mut egui::Ui) {
        let live = self.msq_live_point();
        let keys = self.dialog.is_none() && self.browse.is_none() && self.shot.is_none();
        let buttons = self.tests_possible();
        let Some(v) = &mut self.msq else { return };
        v.live_buttons = buttons;
        match v.show(ui, live, &mut self.show_3d, keys) {
            Some(Ask::Definition) => {
                let ctx = ui.ctx().clone();
                self.pick(&ctx, FileAction::MsqDefinition);
            }
            Some(Ask::Command(label, command)) => self.press(label, &command),
            None => {}
        }
    }

    fn log_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.log_options(ui);
        if let Some(c) = &mut self.teeth {
            c.show(ui);
            return;
        }
        ui.horizontal(|ui| {
            if ui.button(tr(if self.rec.active { "■ Stop log" } else { "● Start log" })).clicked() {
                self.toggle_log();
            }
            if ui.button(tr("Open log…")).clicked() {
                self.pick(&ctx, FileAction::OpenLog);
            }
            let has = self.opened_log.is_some() || !self.rec.log.rows.is_empty();
            if ui.add_enabled(has, egui::Button::new(tr("Save log…"))).clicked() {
                self.pick(&ctx, FileAction::SaveLog);
            }
            if self.opened_log.is_some() && ui.button(tr("Back to my recording")).clicked() {
                self.opened_log = None;
                self.viewer.reset_view();
            }
            ui.separator();
            let log = self.opened_log.as_ref().map_or(&self.rec.log, |l| &l.1);
            let name = self.opened_log.as_ref().map_or(tr("Recording"), |l| l.0.as_str());
            ui.label(trf("{}: {} s, {} rows", &[&name, &format!("{:.0}", log.duration()), &log.rows.len()]));
        });
        let log = self.opened_log.as_ref().map_or(&self.rec.log, |l| &l.1);
        self.viewer.show(ui, log);
    }

    /// The rows above the graph: trigger loggers and what else gets logged.
    fn log_options(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let online = self.link.as_ref().is_some_and(Link::fresh);
        let titles: Vec<String> = self.linked.as_ref().map_or(vec![], |d| d.loggers.iter().map(|l| l.title.clone()).collect());
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Trigger:"));
            if titles.is_empty() {
                ui.weak(tr("connect to a rusEFI to use its trigger loggers"));
            }
            for (i, title) in titles.iter().enumerate() {
                if ui.add_enabled(online && !self.teeth_on, egui::Button::new(tr(title))).clicked() {
                    self.start_teeth(i);
                }
            }
            if self.teeth_on && ui.button(tr("■ Stop trigger logger")).clicked() {
                self.teeth_on = false;
                self.send_log_job(Job::Logger(None));
            }
            let has = self.teeth.as_ref().is_some_and(|c| !c.events.is_empty());
            if ui.add_enabled(has, egui::Button::new(tr("Save trigger log (CSV)…"))).clicked() {
                self.pick(&ctx, FileAction::SaveTrigger);
            }
            if self.teeth.is_some() && !self.teeth_on && ui.button(tr("Back to the datalog")).clicked() {
                self.teeth = None;
            }
        });
        ui.horizontal_wrapped(|ui| {
            let count = self.linked.as_ref().map_or(0, |d| d.log_names.len());
            let label = trf("All channels ({})", &[&count]);
            ui.add_enabled(count > 0 && !self.rec.active, egui::Checkbox::new(&mut self.want_full, label));
            if ui.add_enabled(!self.full.rows.is_empty(), egui::Button::new(trf("Save full log ({} rows)…", &[&self.full.rows.len()]))).clicked() {
                self.pick(&ctx, FileAction::SaveFull);
            }
            ui.separator();
            if ui.add_enabled(self.rec.active, egui::Button::new(tr("Mark   F6"))).clicked() {
                self.add_mark();
            }
            ui.separator();
            ui.checkbox(&mut self.auto_log, tr("Log automatically above"));
            ui.add(egui::DragValue::new(&mut self.auto_log_rpm).range(100.0..=20000.0).speed(50.0).suffix(" rpm"));
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, k)));
        if pressed(Key::S) {
            self.save(ctx, false);
        }
        if pressed(Key::O) {
            self.request_discard(ctx, Discard::Open);
        }
        if pressed(Key::B) {
            if self.can_flash() {
                self.ask_flash();
            } else if self.unburned() {
                self.burn();
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F6)) {
            self.add_mark();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.toggle_log();
        }
    }

    fn take_shot(&mut self, ctx: &egui::Context) {
        let waiting = self.link.as_ref().is_some_and(|l| !l.fresh());
        let Some(shot) = &mut self.shot else { return };
        ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
        shot.frames += 1;
        if shot.frames >= 120 && !shot.requested && (!waiting || shot.frames >= 600) {
            shot.requested = true;
            let slot = shot.image.clone();
            let again = ctx.clone();
            ctx.request_screenshot(move |img| {
                if let Ok(mut s) = slot.lock() {
                    *s = Some(img);
                }
                again.request_repaint();
            });
        }
        let taken = shot.image.lock().ok().and_then(|mut s| s.take());
        if let Some(img) = taken {
            let [w, h] = img.resolution();
            let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
            let result = image::save_buffer_with_format(
                &shot.path,
                &bytes,
                w as u32,
                h as u32,
                image::ExtendedColorType::Rgba8,
                image::ImageFormat::Png,
            );
            if let Err(e) = result {
                eprintln!("could not save the screenshot: {e}");
                std::process::exit(1);
            }
            self.quit_confirmed = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if shot.frames > 3000 {
            eprintln!("no picture arrived from the window");
            std::process::exit(1);
        }
    }
}

/// A gauge as a definition file describes it, the live value it shows, and what
/// to multiply that value by. Settings it refers to come from the open file.
fn dial_from(g: &GaugeDef, file: Option<&TuneFile>) -> (Dial, Option<Ch>, f32) {
    let ch = match g.channel.as_str() {
        "RPMValue" | "rpm" => Some(Ch::Rpm),
        "coolant" | "coolantTemperature" => Some(Ch::Clt),
        "intake" | "intakeTemperature" | "mat" => Some(Ch::Iat),
        "TPSValue" | "tps" | "throttle" => Some(Ch::Tps),
        "MapPressure" | "MAPValue" | "map" => Some(Ch::Map),
        "selectedAfrLambda1" | "AFRValue" | "lambdaValue" | "afr" => Some(Ch::Afr),
        "VBatt" | "batteryVoltage" => Some(Ch::Batt),
        "sparkDwell" | "dwell" => Some(Ch::Dwell),
        "correctedIgnitionAdvance" | "advance" => Some(Ch::Advance),
        "actualLastInjection" | "pulseWidth" => Some(Ch::Pw),
        "injectorDutyCycle" | "dutyCycle" => Some(Ch::Duty),
        "currentVe" | "veCurr" => Some(Ch::Ve),
        _ => None,
    };
    let mut dial = Dial::of(ch.unwrap_or(Ch::Rpm));
    let number = |n: &Num| match n {
        Num::None => None,
        Num::Lit(v) => Some(*v as f32),
        Num::Expr(e) => file.and_then(|f| f.eval(e)).map(|v| v as f32),
    };
    let fallback = [dial.min, dial.max, dial.zones[0], dial.zones[1], dial.zones[2], dial.zones[3]];
    let known = ch.is_some();
    let [min, max, a, b, c, d] =
        std::array::from_fn(|i| number(&g.limits[i]).unwrap_or(if known { fallback[i] } else { [0.0, 100.0, -1e9, -1e9, 1e9, 1e9][i] }));
    if max > min {
        (dial.min, dial.max, dial.zones) = (min, max, [a, b, c, d]);
    }
    dial.title = g.title.clone();
    let units = match file {
        Some(f) => f.units_text(&g.units),
        None => (!g.units.starts_with('{')).then(|| g.units.clone()),
    };
    match units {
        Some(u) => dial.units = u,
        None if !known => dial.units.clear(),
        None => {}
    }
    if let Some(digits) = number(&g.digits) {
        dial.decimals = digits.clamp(0.0, 3.0) as usize;
    }
    // A mixture gauge marked out in lambda.
    let scale = if ch == Some(Ch::Afr) && dial.max < 3.0 { 1.0 / 14.7 } else { 1.0 };
    (dial, ch, scale)
}

pub fn table_to_csv(t: &Table, names: (String, String), spec: &Spec) -> String {
    let mut out = format!("{}\\{}", names.1, names.0).replace(',', " ");
    for &x in &t.x {
        out.push_str(&format!(",{}", axis_number(x)));
    }
    out.push('\n');
    for r in (0..t.ny()).rev() {
        out.push_str(&axis_number(t.y[r]));
        for c in 0..t.nx() {
            out.push_str(&format!(",{:.*}", spec.decimals.max(1), t.get(c, r)));
        }
        out.push('\n');
    }
    out
}

/// Read a table written by `table_to_csv`; the axes must have the same size.
pub fn table_from_csv(t: &Table, spec: &Spec, text: &str) -> Result<Vec<f32>, String> {
    let wrong = || trf("The CSV needs a header row plus {} rows of {} numbers.", &[&t.ny(), &t.nx()]);
    let lines: Vec<&str> = text.lines().skip(1).filter(|l| !l.trim().is_empty()).collect();
    if lines.len() != t.ny() {
        return Err(wrong());
    }
    let mut z = vec![0.0; t.nx() * t.ny()];
    for (i, line) in lines.iter().enumerate() {
        let row = t.ny() - 1 - i;
        let fields: Vec<&str> = line.split(',').skip(1).collect();
        if fields.len() != t.nx() {
            return Err(wrong());
        }
        for (c, f) in fields.iter().enumerate() {
            let v: f32 = f.trim().parse().map_err(|_| wrong())?;
            if !v.is_finite() {
                return Err(wrong());
            }
            z[row * t.nx() + c] = v.clamp(spec.lo, spec.hi);
        }
    }
    Ok(z)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let elapsed = self.last_tick.elapsed().as_secs_f32();
        self.last_tick = Instant::now();
        if self.shot.is_some() {
            self.advance(1.0 / 60.0);
            self.take_shot(ctx);
            return;
        }
        let mut left = elapsed.min(0.25);
        while left > 0.0 {
            let dt = left.min(0.02);
            self.advance(dt);
            left -= dt;
        }
        self.poll_picker();
        self.go_online_when_ready();
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_confirmed && self.dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            self.dialog = Some(Dialog::Unsaved(Discard::Quit));
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    fn on_exit(&mut self) {
        self.end_project();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.shot.is_none() {
            self.shortcuts(&ctx);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).next());
        if let Some(path) = dropped {
            if self.dirty() {
                self.say("Save your changes before opening another file.");
            } else {
                self.file_chosen(FileAction::Open, &path);
            }
        }
        egui::Panel::top("menu").show(ui, |ui| {
            ui.add_space(3.0);
            self.menus(ui);
            ui.add_space(1.0);
            self.settings_menus(ui);
            ui.add_space(1.0);
        });
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.add_space(2.0);
            self.tabs(ui);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(3.0);
            self.status(ui);
            ui.add_space(3.0);
        });
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Dashboard => self.dashboard(ui),
            Tab::AutoTune => self.autotune_screen(ui),
            Tab::Logs => self.log_screen(ui),
            Tab::Msq => self.msq_screen(ui),
        });
        self.table_window(&ctx);
        self.flash_window(&ctx);
        self.test_window(&ctx);
        crate::dialogs::show(self, &ctx);
        match self.browse.as_mut().map(|b| b.show(&ctx)) {
            Some(Choice::Open(dir)) => {
                self.browse = None;
                self.open_project(&dir);
            }
            Some(Choice::Cancel) => self.browse = None,
            Some(Choice::Stay) | None => {}
        }
        let title = match &self.project {
            Some(p) => format!("TuneBench - {}", p.name),
            None => "TuneBench".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

#[cfg(test)]
mod restore_point_tests {
    use super::*;

    #[test]
    fn saving_and_leaving_a_project_keeps_restore_points() {
        let dir = std::env::temp_dir().join(format!("tunebench-restore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projectCfg")).unwrap();
        std::fs::write(dir.join("projectCfg/project.properties"), "projectName=Bench\n").unwrap();
        let tune = dir.join(project::TUNE_FILE);
        std::fs::write(&tune, crate::msq::SAMPLE).unwrap();

        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, None, None, None, None, None, Some(dir.clone()));
        // Something else wrote the file since it was opened.
        let other: &[u8] = b"written by another program";
        std::fs::write(&tune, other).unwrap();
        app.save_msq(&tune);
        let saved = std::fs::read(&tune).unwrap();
        assert_ne!(saved, other);
        app.close_msq();

        let copies: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir.join("restorePoints"))
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
            .collect();
        assert!(copies.iter().any(|c| c.1 == other), "what the save replaced");
        assert!(copies.iter().any(|c| c.1 == saved), "the tune as saved");
        // Named as the original names them: project, date, time.
        let name = &copies[0].0;
        let stamp = name.strip_prefix("Bench_").unwrap().split(".msq").next().unwrap();
        let shape: String = stamp.chars().take(19).map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        assert_eq!(shape, "0000-00-00_00.00.00", "{name}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_project_waits_offline_for_its_engine_computer() {
        let dir = std::env::temp_dir().join(format!("tunebench-online-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projectCfg")).unwrap();
        std::fs::write(dir.join("projectCfg/project.properties"), "projectName=Bench\n").unwrap();
        let tune = crate::msq::SAMPLE.replace("Demo 1", "speeduino 202402");
        std::fs::write(dir.join(project::TUNE_FILE), tune).unwrap();

        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, None, None, None, None, None, Some(dir.clone()));
        assert!(app.auto.armed() && !app.online() && !app.practice());
        // Asking for the practice engine ends the wait.
        app.set_connected(true);
        assert!(!app.auto.armed() && app.practice());
        app.open_project(&dir);
        app.close_msq();
        assert!(!app.auto.armed() && app.practice());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn burning_the_open_tune_keeps_a_copy_and_then_writes_it() {
        use crate::msq::Value;
        let dir = std::env::temp_dir().join(format!("tunebench-burn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ini = crate::rusefi::tests::INI.replace(
            "[Constants]",
            "[Constants]\n pageIdentifier = \"\\x00\\x00\"\n pageSize = 64\n burnCommand = \"B%2i\"\n page = 1\n limit = scalar, U16, 0, \"rpm\", 1, 0, 0, 20000, 0",
        );
        let ini_path = dir.join("rusefi.ini");
        std::fs::write(&ini_path, ini).unwrap();
        let tune = dir.join("t.msq");
        std::fs::write(
            &tune,
            "<?xml version=\"1.0\"?>\n<msq><versionInfo signature=\"rusEFI test.1.2.3\"/><page><constant name=\"limit\">9000.0</constant></page></msq>\n",
        )
        .unwrap();

        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, None, None, None, None, None, None);
        assert!(app.open_msq(&tune, Some(&ini_path)));
        app.load_definition(&ini_path);
        app.use_rusefi = true;
        let (port, done, ecu) = crate::ecu::tests::fake_rusefi(vec![0; 64], 0, 0);
        app.connect_real(&port);
        let wait = |app: &mut App, until: &dyn Fn(&App) -> bool| {
            let started = Instant::now();
            while !until(app) {
                assert!(started.elapsed() < Duration::from_secs(15), "{:?}", app.message);
                app.read_real(0.01);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut app, &|a| a.can_flash());
        // Saving while online offers the burn.
        app.save_msq(&tune);
        wait(&mut app, &|a| matches!(a.flash, Some(Flashing::Confirm(_))));
        let Some(Flashing::Confirm(plan)) = app.flash.take() else { unreachable!() };
        assert_eq!(plan.changes, ["limit: 0.0 → 9000.0"]);
        app.start_burn(plan);
        wait(&mut app, &|a| a.flash.is_none());
        drop(app);
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let ecu = ecu.join().unwrap();
        assert_eq!(ecu.flash[..2], 9000u16.to_le_bytes());

        let copy = std::fs::read_dir(dir.join("restorePoints"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|x| x == "msq"))
            .expect("a copy of what the engine computer held");
        let held = crate::msq::Msq::load(&copy).unwrap();
        assert_eq!(held.entries[held.index("limit").unwrap()].value, Value::Numbers(vec![0.0]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
