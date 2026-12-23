#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod autolink;
mod autotune;
mod channels;
mod datalog;
mod dialogs;
mod ecu;
mod ecudef;
mod flash;
mod gauges;
mod lang;
mod msq;
mod msqview;
mod project;
mod reqfuel;
mod rusefi;
mod sim;
mod surface;
mod table;
mod theme;
mod trigger;
mod tune;
mod tunefile;

use eframe::egui;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

fn main() -> eframe::Result {
    let mut screenshot = None;
    let mut view = None;
    let mut port = None;
    let mut ini = None;
    let mut msq = None;
    let mut folder = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--screenshot") => match args.next() {
                Some(p) => screenshot = Some(PathBuf::from(p)),
                None => {
                    eprintln!("--screenshot needs a file name");
                    std::process::exit(2);
                }
            },
            // Which screen a screenshot shows.
            Some("--view") => view = args.next().and_then(|v| v.into_string().ok()),
            // Connect to a real engine computer straight away.
            Some("--port") => port = args.next().and_then(|v| v.into_string().ok()),
            // A definition file: for the .msq being opened, or else rusEFI's.
            Some("--ini") => ini = args.next().map(PathBuf::from),
            // A tune file to open, also accepted on its own.
            Some("--msq") => msq = args.next().map(PathBuf::from),
            // A project folder, also accepted on its own.
            Some("--project") => folder = args.next().map(PathBuf::from),
            _ if project::is_project(std::path::Path::new(&a)) => folder = Some(PathBuf::from(a)),
            _ if std::path::Path::new(&a).extension().is_some_and(|x| x.eq_ignore_ascii_case("msq")) => {
                msq = Some(PathBuf::from(a))
            }
            _ => {}
        }
    }

    install_panic_log();
    // Each run writes its own log, so it says how far this start got.
    let _ = std::fs::remove_file(log_path());
    log_line(&format!("TuneBench {} starting, {}", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH));
    let quiet = screenshot.is_some();
    // Where one graphics path fails, another often still works. Windows is kept
    // off Vulkan altogether: Intel's driver there (igvk64.dll) can crash the
    // whole program while being loaded, which no retry can catch.
    let order: &[Option<&str>] =
        if cfg!(windows) { &[Some("dx12"), Some("gl")] } else { &[None, Some("gl"), Some("vulkan")] };
    let backends = if std::env::var_os("WGPU_BACKEND").is_some() { &[None][..] } else { order };
    let mut failure = None;
    for &backend in backends {
        if let Some(name) = backend {
            std::env::set_var("WGPU_BACKEND", name);
        }
        log_line(&format!("opening the window (WGPU_BACKEND={})", backend.unwrap_or("default")));
        let started = Rc::new(Cell::new(false));
        let running = started.clone();
        let (screenshot, view, port) = (screenshot.clone(), view.clone(), port.clone());
        let (ini, msq, folder) = (ini.clone(), msq.clone(), folder.clone());
        let result = eframe::run_native(
            "TuneBench",
            window_options(quiet),
            Box::new(move |cc| {
                running.set(true);
                match &cc.wgpu_render_state {
                    Some(state) => {
                        let info = state.adapter.get_info();
                        log_line(&format!("window open: {} ({:?}, driver {})", info.name, info.backend, info.driver_info));
                    }
                    None => log_line("window open"),
                }
                Ok(Box::new(app::App::new(&cc.egui_ctx, screenshot, view, port, ini, msq, folder)))
            }),
        );
        match result {
            Ok(()) => {
                log_line("closed normally");
                return Ok(());
            }
            Err(e) => {
                log_line(&format!("start failed (WGPU_BACKEND={}): {e}", backend.unwrap_or("default")));
                // A window that had already opened is not opened a second time.
                let opened = started.get();
                failure = Some(e);
                if opened {
                    break;
                }
            }
        }
    }
    let error = failure.expect("at least one attempt was made");
    if !quiet {
        report(&error.to_string());
    }
    Err(error)
}

fn window_options(quiet: bool) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("TuneBench")
        .with_app_id("tunebench")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([1000.0, 660.0]);
    if quiet {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if quiet {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }));
    }
    options
}

/// Where start-up trouble is written: a windowed program on Windows has
/// nowhere else to say it.
fn log_path() -> PathBuf {
    let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("TuneBench").join("start.log")
}

fn log_line(text: &str) {
    use std::io::Write;
    eprintln!("{text}");
    let path = log_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{text}");
    }
}

fn install_panic_log() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_line(&format!("panic: {info}"));
        if cfg!(windows) {
            report(&info.to_string());
        }
        usual(info);
    }));
}

fn report(what: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("TuneBench")
        .set_description(format!("{what}\n\n{}", log_path().display()))
        .show();
}
