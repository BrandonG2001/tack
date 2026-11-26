//! Loading and saving notes as JSON.
//!
//! Notes live in the platform data directory (`%APPDATA%\sticky_notes` on Windows,
//! `~/.local/share/sticky_notes` on Linux). If a folder named [`PORTABLE_DIR`] exists next to
//! the executable, notes are stored there instead, which makes the app fully portable
//! (e.g. on a USB stick).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::note::NoteStore;

/// Folder next to the executable that switches the app into portable mode.
pub const PORTABLE_DIR: &str = "sticky_notes_data";

/// Folder created inside the platform data directory.
const APP_DIR: &str = "sticky_notes";

/// Name of the notes file.
const FILE_NAME: &str = "notes.json";

/// Errors that can occur while reading or writing the notes file.
#[derive(Debug, Error)]
pub enum StorageError {
    /// The operating system reports no per-user data directory.
    #[error("could not determine a data directory for this user")]
    NoDataDir,
    /// A filesystem operation failed.
    #[error("could not access {path}: {source}")]
    Io {
        /// File or directory involved.
        path: PathBuf,
        /// Underlying OS error.
        source: io::Error,
    },
    /// The notes file exists but is not valid JSON for a [`NoteStore`].
    #[error("notes file {path} is corrupt: {source}")]
    Corrupt {
        /// The corrupt file.
        path: PathBuf,
        /// Parse failure details.
        source: serde_json::Error,
    },
}

/// Build a closure that wraps an [`io::Error`] with the path it relates to.
fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StorageError + '_ {
    move |source| StorageError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Determine where the notes file lives.
///
/// # Returns
///
/// `<exe dir>/sticky_notes_data/notes.json` in portable mode, otherwise
/// `<data dir>/sticky_notes/notes.json`.
///
/// # Errors
///
/// Returns [`StorageError::NoDataDir`] if not portable and no data directory exists.
pub fn data_file_path() -> Result<PathBuf, StorageError> {
    let portable = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(PORTABLE_DIR)))
        .filter(|dir| dir.is_dir());
    let dir = match portable {
        Some(dir) => dir,
        None => dirs::data_dir()
            .ok_or(StorageError::NoDataDir)?
            .join(APP_DIR),
    };
    Ok(dir.join(FILE_NAME))
}

/// Load notes from `path`.
///
/// # Returns
///
/// The stored notes, or an empty store if the file does not exist yet.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the file cannot be read and [`StorageError::Corrupt`] if it
/// cannot be parsed.
pub fn load(path: &Path) -> Result<NoteStore, StorageError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(NoteStore::default()),
        Err(error) => return Err(io_error(path)(error)),
    };
    serde_json::from_slice(&bytes).map_err(|source| StorageError::Corrupt {
        path: path.to_path_buf(),
        source,
    })
}

/// Atomically save notes to `path`, creating parent directories as needed.
///
/// The data is written to a temporary file first and then renamed over the target, so a crash
/// mid-write can never leave a truncated notes file.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if any filesystem operation fails.
pub fn save(path: &Path, store: &NoteStore) -> Result<(), StorageError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_error(dir))?;
    }
    // Compact JSON: smallest file and fastest to write. Serializing plain data cannot fail.
    let bytes = serde_json::to_vec(store).expect("NoteStore always serializes to JSON");
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes).map_err(io_error(&temp))?;
    // `rename` replaces an existing file on both Windows and Unix.
    fs::rename(&temp, path).map_err(io_error(path))
}

/// Move a corrupt notes file aside so it is not overwritten by the next save.
///
/// # Returns
///
/// Path of the backup file.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the file cannot be renamed.
pub fn back_up_corrupt(path: &Path) -> Result<PathBuf, StorageError> {
    let backup = path.with_extension("json.corrupt");
    fs::rename(path, &backup).map_err(io_error(path))?;
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_loads_empty_store() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = load(&dir.path().join(FILE_NAME)).expect("missing file is fine");
        assert_eq!(store, NoteStore::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested").join(FILE_NAME);
        let mut store = NoteStore::default();
        let id = store.create_note();
        store.get_mut(id).expect("exists").text = String::from("**hi** \u{2022} there");
        store.zoom = 1.5;

        save(&path, &store).expect("save");
        assert_eq!(load(&path).expect("load"), store);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn corrupt_file_is_reported_and_backed_up() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, b"{not json").expect("write");

        assert!(matches!(load(&path), Err(StorageError::Corrupt { .. })));
        let backup = back_up_corrupt(&path).expect("backup");
        assert!(backup.exists());
        assert!(!path.exists());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, br#"{"notes":[{"id":3}]}"#).expect("write");
        let store = load(&path).expect("load");
        assert!((store.zoom - 1.0).abs() < f32::EPSILON);
        assert_eq!(store.notes.len(), 1);
    }

    #[test]
    fn data_path_ends_with_file_name() {
        let path = data_file_path().expect("data dir available in tests");
        assert!(path.ends_with(FILE_NAME));
    }
}
