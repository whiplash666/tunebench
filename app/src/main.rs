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
use std::path::PathBuf;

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

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("TuneBench")
        .with_app_id("tunebench")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([1000.0, 660.0]);
    let quiet = screenshot.is_some();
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

    eframe::run_native(
        "TuneBench",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, screenshot, view, port, ini, msq, folder)))),
    )
}
