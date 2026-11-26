//! Sticky Notes: a minimal, fast, memory-efficient sticky notes app with rich-text formatting.

// Release builds on Windows are GUI apps: do not open a console window next to them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod editing;
mod editor;
mod markup;
mod note;
mod storage;
mod theme;

use anyhow::{Context as _, anyhow};
use eframe::egui::ViewportBuilder;

use crate::app::{APP_ID, StickyApp};
use crate::note::NoteStore;
use crate::storage::StorageError;

/// Load notes, recovering from a corrupt file by moving it aside.
///
/// # Returns
///
/// The notes plus an optional message to show the user.
fn load_notes(path: &std::path::Path) -> (NoteStore, Option<String>) {
    match storage::load(path) {
        Ok(store) => (store, None),
        Err(error @ StorageError::Corrupt { .. }) => {
            let message = match storage::back_up_corrupt(path) {
                Ok(backup) => format!("{error}. It was moved to {}.", backup.display()),
                Err(backup_error) => format!("{error}. Backup failed: {backup_error}"),
            };
            (NoteStore::default(), Some(message))
        }
        Err(error) => (NoteStore::default(), Some(error.to_string())),
    }
}

fn main() -> anyhow::Result<()> {
    let data_path = storage::data_file_path().context("locating the notes file")?;
    let (store, status) = load_notes(&data_path);

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Sticky Notes")
            .with_app_id(APP_ID)
            .with_inner_size([300.0, 380.0])
            .with_min_inner_size([240.0, 200.0]),
        renderer: eframe::Renderer::Glow,
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "Sticky Notes",
        options,
        Box::new(move |cc| Ok(Box::new(StickyApp::new(cc, store, data_path, status)))),
    )
    // eframe's error type is not `Send + Sync`, so convert it to text for `anyhow`.
    .map_err(|error| anyhow!("failed to start the GUI: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_notes_are_recovered() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        std::fs::write(&path, b"garbage").expect("write");
        let (store, status) = load_notes(&path);
        assert_eq!(store, NoteStore::default());
        assert!(status.is_some_and(|message| message.contains("moved")));
    }

    #[test]
    fn missing_notes_load_silently() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (store, status) = load_notes(&dir.path().join("notes.json"));
        assert!(store.notes.is_empty());
        assert!(status.is_none());
    }
}
