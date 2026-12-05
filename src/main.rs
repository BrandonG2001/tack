//! Tack: a minimal, fast, memory-efficient sticky notes app with rich-text formatting.

// Release builds on Windows are GUI apps: do not open a console window next to them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context as _, anyhow};
use eframe::egui::{self, ViewportBuilder};
// The binary is its own crate, so it reaches the library by the package name `tack`.
use tack::app::{APP_ID, APP_NAME, TackApp, app_icon, save_on_panic};
use tack::autostart::HIDDEN_ARG;
use tack::error_log::ErrorLog;
use tack::note::NoteStore;
use tack::storage::{self, StorageError};

/// Load notes, recovering from a corrupt file by moving it aside.
///
/// # Returns
///
/// The notes plus an optional message to show the user.
///
/// # Errors
///
/// Returns any error other than a corrupt file. Starting with an empty store in that case
/// would let the next autosave overwrite notes that are still on disk.
fn load_notes(path: &Path) -> Result<(NoteStore, Option<String>), StorageError> {
    match storage::load(path) {
        Ok(store) => Ok((store, None)),
        Err(error @ StorageError::Corrupt { .. }) => {
            let message = match storage::back_up_corrupt(path) {
                Ok(backup) => format!("{error}. It was moved to {}.", backup.display()),
                Err(backup_error) => format!("{error}. Backup failed: {backup_error}"),
            };
            Ok((NoteStore::default(), Some(message)))
        }
        Err(error) => Err(error),
    }
}

/// Native options shared by every window the app opens at startup.
fn native_options(viewport: ViewportBuilder) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: viewport
            .with_title(APP_NAME)
            .with_app_id(APP_ID)
            .with_icon(app_icon()),
        renderer: eframe::Renderer::Glow,
        ..eframe::NativeOptions::default()
    }
}

/// Find the notes, set up the error log, then run Tack, logging the error that stops it.
///
/// # Errors
///
/// Returns an error if the notes folder cannot be found, or as [`start`] does.
fn run() -> anyhow::Result<()> {
    let data_path = storage::data_file_path().context("locating the notes file")?;
    let log = ErrorLog::beside(&data_path);
    log_crashes(log.clone());
    start(data_path).inspect_err(|error| log.record(&format!("{error:#}")))
}

/// Record every crash in `log`, then report it as Rust normally does (on stderr).
fn log_crashes(log: ErrorLog) {
    // `take_hook` returns the current panic handler, so the new one can still call it.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log.record_panic(info);
        report(info);
    }));
}

/// Lock the data folder, load the notes and run the GUI until it is closed.
///
/// # Errors
///
/// Returns an error if another copy is running, the notes cannot be read, or the GUI fails.
fn start(data_path: PathBuf) -> anyhow::Result<()> {
    // `_instance` is held until `start` returns; the leading underscore only silences the
    // unused variable lint. A bare `_` would drop (and unlock) it immediately.
    let _instance = storage::lock_single_instance(&data_path)?;
    let (store, status) = load_notes(&data_path)?;
    // Set by the "start with the computer" entry, so Tack starts in the tray.
    let start_hidden = std::env::args_os().skip(1).any(|arg| arg == HIDDEN_ARG);

    let viewport = ViewportBuilder::default()
        .with_inner_size([300.0, 380.0])
        .with_min_inner_size([300.0, 200.0]);
    // Set once the app exists, so a crash can still save the notes typed just before it.
    let crash_saver = OnceLock::new();
    let register = &crash_saver;
    save_on_panic(&crash_saver, || {
        eframe::run_native(
            APP_NAME,
            native_options(viewport),
            Box::new(move |cc| {
                let app = TackApp::new(cc, store, data_path, status, start_hidden)?;
                // `set` only fails if already set, which cannot happen: this runs once.
                let _ = register.set(app.crash_saver());
                Ok(Box::new(app))
            }),
        )
    })
    // eframe's error type is not `Send + Sync`, so convert it to text for `anyhow`.
    .map_err(|error| anyhow!("failed to start the GUI: {error}"))
}

/// Show `message` in a small window, since release builds on Windows have no console.
fn show_error(message: String) {
    let viewport = ViewportBuilder::default()
        .with_inner_size([380.0, 120.0])
        .with_resizable(false);
    // Nothing more can be done if even this window fails to open; the error is still returned
    // from `main` and printed to stderr.
    let _ = eframe::run_ui_native(APP_NAME, native_options(viewport), move |ui, _frame| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(&message);
            ui.add_space(8.0);
            if ui.button("OK").clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    });
}

fn main() -> anyhow::Result<()> {
    // `{:#}` prints the whole error chain on one line, e.g. "locating the notes file: ...".
    run().inspect_err(|error| show_error(format!("{error:#}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_notes_are_recovered() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        std::fs::write(&path, b"garbage").expect("write");
        let (store, status) = load_notes(&path).expect("corrupt files are recoverable");
        assert_eq!(store, NoteStore::default());
        assert!(status.is_some_and(|message| message.contains("moved")));
    }

    #[test]
    fn missing_notes_load_silently() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (store, status) = load_notes(&dir.path().join("notes.json")).expect("load");
        assert!(store.notes.is_empty());
        assert!(status.is_none());
    }

    #[test]
    fn unreadable_notes_stop_startup() {
        let dir = tempfile::tempdir().expect("temp dir");
        // A directory where the file should be cannot be read as a file.
        let path = dir.path().join("notes.json");
        std::fs::create_dir(&path).expect("dir");
        assert!(matches!(load_notes(&path), Err(StorageError::Io { .. })));
    }
}
