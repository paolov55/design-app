// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod app;
mod canvas;
mod editor;
mod heic;
mod icons;
mod image_edits;
mod interface_size;
mod keymap;
mod language;
mod language_fonts;
mod looks;
mod mirror;
#[cfg(feature = "ai-remove")]
mod model_store;
mod palette;
mod panels;
mod sample;
mod selection;
mod slides;
mod sums;
mod theme;
mod updates;

use std::path::PathBuf;
use std::process::ExitCode;

use eframe::egui;
use tandem_core::{TextEngine, io};

const USAGE: &str = "Usage:
  kinwell-design [design.kinwell | .psd | .svg | …]  open the editor
  kinwell-design feed.svg story.svg …                one design with a format for each file
  kinwell-design --sample                            open the editor with the example design
  kinwell-design --export FOLDER design.kinwell      write one PNG per format, without a window
  kinwell-design --export FOLDER design.kinwell --preset NAME
                                                     write what an export preset says, e.g. print
  kinwell-design --export FOLDER design.kinwell --data rows.csv [--preset NAME]
                                                     one set of files for each row of a CSV or .xlsx file
  kinwell-design --package FOLDER design.kinwell     copy the design, its pictures and fonts
  kinwell-design mcp-stdio [--port N]                for AI assistants: connect to the open editor";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // Before anything reads them. An assistant's helper reads none.
    if args.first() != Some(&"mcp-stdio") {
        app::bring_old_files();
    }
    match args.as_slice() {
        ["--export", folder, file] => done(export(folder.into(), file.into(), None)),
        ["--export", folder, file, "--preset", preset] => {
            done(export(folder.into(), file.into(), Some(preset)))
        }
        ["--export", folder, file, "--data", data] => done(versions(folder, file, data, None)),
        ["--export", folder, file, "--data", data, "--preset", preset]
        | ["--export", folder, file, "--preset", preset, "--data", data] => {
            done(versions(folder, file, data, Some(preset)))
        }
        ["--package", folder, file] => done(package(folder, file)),
        // Started by an AI assistant; stdout carries the protocol, so print nothing else.
        ["mcp-stdio", rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(ToString::to_string).collect();
            match ai_bridge::service::run_stdio(&rest) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        ["--sample"] => window(Vec::new(), true),
        files if files.iter().all(|f| !f.starts_with('-')) => {
            window(files.iter().map(PathBuf::from).collect(), false)
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn done(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn versions(folder: &str, file: &str, data: &str, preset: Option<&str>) -> Result<(), String> {
    let file = PathBuf::from(file);
    let doc = io::open(&file)?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned());
    let made = app::export_from_file(
        preset,
        doc,
        data.as_ref(),
        stem.as_deref().unwrap_or("design"),
        folder.as_ref(),
    )?;
    for path in made.files {
        println!("{}", path.display());
    }
    for problem in made.problems {
        eprintln!("{problem}");
    }
    Ok(())
}

fn package(folder: &str, file: &str) -> Result<(), String> {
    let file = PathBuf::from(file);
    let doc = io::open(&file)?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned());
    let stem = stem.as_deref().unwrap_or("design");
    let made = app::package(&doc, &TextEngine::new(), stem, folder.as_ref())?;
    println!("{}", made.summary());
    Ok(())
}

fn export(folder: PathBuf, file: PathBuf, preset: Option<&str>) -> Result<(), String> {
    let doc = io::open(&file)?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "design".into());
    let written = match preset {
        Some(preset) => app::export_with_preset(preset, doc, &stem, &folder)?,
        None => io::export_png(&doc, &mut TextEngine::new(), &folder, &stem, 1.0)?,
    };
    for path in written {
        println!("{}", path.display());
    }
    Ok(())
}

fn window(open: Vec<PathBuf>, sample: bool) -> ExitCode {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Kinwell Design")
        .with_app_id("kinwell-design")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([1100.0, 700.0]);
    if cfg!(target_os = "macos") {
        // An empty icon keeps the one in the app bundle. With none set, eframe
        // would put its own logo in the Dock.
        viewport = viewport.with_icon(egui::IconData::default());
    } else if let Ok(icon) = eframe::icon_data::from_png_bytes(tandem_icons::app::WINDOW_PNG) {
        viewport = viewport.with_icon(icon);
    }
    language::start();
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // Files double-clicked in Finder arrive this way, not as arguments.
    tandem_macos_open::install();
    let result = eframe::run_native(
        "Kinwell Design",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            tandem_macos_open::set_waker(move || ctx.request_repaint());
            let ctx = cc.egui_ctx.clone();
            tandem_core::photo::on_ready(move || ctx.request_repaint());
            let ctx = cc.egui_ctx.clone();
            updates::start(move || ctx.request_repaint());
            Ok(Box::new(app::TandemApp::new(cc, open, sample)))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Kinwell Design could not start: {error}");
            ExitCode::FAILURE
        }
    }
}
