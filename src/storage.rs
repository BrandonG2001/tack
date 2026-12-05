//! Loading and saving notes as JSON, and the single-instance lock.
//!
//! Notes live in the platform data directory (`%APPDATA%\tack` on Windows,
//! `~/.local/share/tack` on Linux). If a folder named [`PORTABLE_DIR`] exists next to the
//! executable, notes are stored there instead, which makes the app fully portable (e.g. on a
//! USB stick). Folders from before the app was renamed to Tack are adopted automatically.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::note::{FORMAT_VERSION, NoteStore};

/// Folder next to the executable that switches the app into portable mode.
pub const PORTABLE_DIR: &str = "tack_data";

/// Folder created inside the platform data directory.
const APP_DIR: &str = "tack";

/// Portable folder name used before the rename to Tack.
const LEGACY_PORTABLE_DIR: &str = "sticky_notes_data";

/// Data folder name used before the rename to Tack.
const LEGACY_APP_DIR: &str = "sticky_notes";

/// Name of the notes file.
const FILE_NAME: &str = "notes.json";

/// Name of the file locked while the app runs, next to the notes file.
const LOCK_FILE_NAME: &str = "tack.lock";

/// Errors that can occur while reading or writing the notes file.
#[derive(Debug, Error)]
pub enum StorageError {
    /// The operating system reports no per-user data directory.
    #[error("could not determine a data directory for this user")]
    NoDataDir,
    /// Another copy of the app already holds the lock on the data folder.
    #[error("Tack is already running")]
    AlreadyRunning,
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
    /// The notes file was written by a newer version of the app.
    #[error(
        "notes file {path} uses format version {found}; this build supports up to {FORMAT_VERSION}"
    )]
    UnsupportedVersion {
        /// The notes file.
        path: PathBuf,
        /// Format version found in the file.
        found: u32,
    },
}

/// Proof that this process is the only running copy of the app.
///
/// The OS releases the lock when this value is dropped or the process exits, even after a crash.
#[derive(Debug)]
#[must_use = "the single-instance lock is released as soon as this value is dropped"]
pub struct InstanceLock {
    /// Held only to keep the lock alive.
    _file: File,
}

/// Build a closure that wraps an [`io::Error`] with the path it relates to.
pub(crate) fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StorageError + '_ {
    move |source| StorageError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Create the parent directory of `path` if it is missing.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the directory cannot be created.
fn create_parent(path: &Path) -> Result<(), StorageError> {
    match path.parent() {
        Some(dir) => fs::create_dir_all(dir).map_err(io_error(dir)),
        None => Ok(()),
    }
}

/// Move a folder from before the rename to Tack to its new name.
///
/// # Arguments
///
/// * `dir` - The folder the app uses now
/// * `legacy` - The folder the app used before the rename
///
/// # Returns
///
/// `dir`, after moving `legacy` there when only the legacy folder exists. If that move fails,
/// `legacy` is returned so existing notes stay reachable.
fn adopt_legacy_dir(dir: PathBuf, legacy: PathBuf) -> PathBuf {
    if dir.exists() || !legacy.is_dir() {
        return dir;
    }
    match fs::rename(&legacy, &dir) {
        Ok(()) => dir,
        Err(_) => legacy,
    }
}

/// Determine where the notes file lives.
///
/// # Returns
///
/// `<exe dir>/tack_data/notes.json` in portable mode, otherwise `<data dir>/tack/notes.json`.
///
/// # Errors
///
/// Returns [`StorageError::NoDataDir`] if not portable and no data directory exists.
pub fn data_file_path() -> Result<PathBuf, StorageError> {
    let exe = std::env::current_exe().ok();
    data_file_in(exe.as_deref().and_then(Path::parent), dirs::data_dir())
}

/// Resolve the notes file from the executable's folder and the platform data directory.
///
/// Split out of [`data_file_path`] so tests can use temporary folders instead of real ones.
///
/// # Arguments
///
/// * `exe_dir` - Folder holding the executable, if known
/// * `data_dir` - The platform's per-user data directory, if any
///
/// # Errors
///
/// Returns [`StorageError::NoDataDir`] if not portable and `data_dir` is `None`.
fn data_file_in(
    exe_dir: Option<&Path>,
    data_dir: Option<PathBuf>,
) -> Result<PathBuf, StorageError> {
    let portable = exe_dir
        .map(|parent| adopt_legacy_dir(parent.join(PORTABLE_DIR), parent.join(LEGACY_PORTABLE_DIR)))
        .filter(|dir| dir.is_dir());
    let dir = match portable {
        Some(dir) => dir,
        None => {
            let data = data_dir.ok_or(StorageError::NoDataDir)?;
            adopt_legacy_dir(data.join(APP_DIR), data.join(LEGACY_APP_DIR))
        }
    };
    Ok(dir.join(FILE_NAME))
}

/// Whether `data_path` is a portable notes file, kept in [`PORTABLE_DIR`] next to the program.
///
/// # Arguments
///
/// * `data_path` - The notes file in use, from [`data_file_path`]
#[must_use]
pub fn is_portable(data_path: &Path) -> bool {
    let exe = std::env::current_exe().ok();
    is_portable_in(data_path, exe.as_deref().and_then(Path::parent))
}

/// [`is_portable`] for the program folder `exe_dir`, so tests can use temporary folders.
fn is_portable_in(data_path: &Path, exe_dir: Option<&Path>) -> bool {
    exe_dir.is_some_and(|dir| data_path.parent() == Some(&dir.join(PORTABLE_DIR)))
}

/// Make sure no other copy of the app uses the same notes file.
///
/// Two copies would each autosave their own view of the notes, and the last one to write would
/// silently discard the other's changes.
///
/// # Arguments
///
/// * `data_path` - The notes file; the lock file is created next to it
///
/// # Returns
///
/// A lock that must be kept alive for as long as the app runs.
///
/// # Errors
///
/// Returns [`StorageError::AlreadyRunning`] if another copy holds the lock, and
/// [`StorageError::Io`] if the lock file cannot be created or locked.
pub fn lock_single_instance(data_path: &Path) -> Result<InstanceLock, StorageError> {
    let path = data_path.with_file_name(LOCK_FILE_NAME);
    create_parent(&path)?;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(io_error(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(InstanceLock { _file: file }),
        Err(TryLockError::WouldBlock) => Err(StorageError::AlreadyRunning),
        Err(TryLockError::Error(source)) => Err(StorageError::Io { path, source }),
    }
}

/// Load notes from `path`.
///
/// # Returns
///
/// The stored notes, or an empty store if the file does not exist yet.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the file cannot be read, [`StorageError::Corrupt`] if it
/// cannot be parsed, and [`StorageError::UnsupportedVersion`] if a newer app wrote it.
pub fn load(path: &Path) -> Result<NoteStore, StorageError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(NoteStore::default()),
        Err(error) => return Err(io_error(path)(error)),
    };
    let mut store: NoteStore =
        serde_json::from_slice(&bytes).map_err(|source| StorageError::Corrupt {
            path: path.to_path_buf(),
            source,
        })?;
    store
        .upgrade_format()
        .map_err(|found| StorageError::UnsupportedVersion {
            path: path.to_path_buf(),
            found,
        })?;
    Ok(store)
}

/// Serialize notes into the bytes of a notes file.
///
/// Compact JSON: the smallest file and the fastest to write.
#[must_use]
pub fn to_bytes(store: &NoteStore) -> Vec<u8> {
    // Plain structs, strings and numbers always serialize, so this cannot fail.
    serde_json::to_vec(store).expect("NoteStore always serializes to JSON")
}

/// Durably and atomically replace the file at `path` with `bytes`, creating parent
/// directories as needed.
///
/// The data is written to a temporary file, flushed to the disk, and then renamed over the
/// target, so neither a crash nor a power loss can leave a truncated file.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if any filesystem operation fails.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    create_parent(path)?;
    let temp = path.with_extension("json.tmp");
    // The file is closed at the end of this block: Windows cannot rename an open file.
    {
        let mut file = File::create(&temp).map_err(io_error(&temp))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(io_error(&temp))?;
    }
    // `rename` replaces an existing file on both Windows and Unix.
    fs::rename(&temp, path).map_err(io_error(path))
}

/// Durably and atomically save notes to `path`: [`to_bytes`] then [`write_atomic`].
///
/// # Errors
///
/// Returns [`StorageError::Io`] if any filesystem operation fails.
pub fn save(path: &Path, store: &NoteStore) -> Result<(), StorageError> {
    write_atomic(path, &to_bytes(store))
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
    use crate::note::Timestamp;

    #[test]
    fn missing_file_loads_empty_store() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = load(&dir.path().join(FILE_NAME)).expect("missing file is fine");
        assert_eq!(store, NoteStore::default());
    }

    /// A notes file in format `version`, kept in the repository so every later build must still
    /// read it (see `docs/notes-format.md`).
    fn fixture(version: u32) -> PathBuf {
        // `env!` is read at compile time: the crate's folder, wherever the tests run from.
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/notes_v{version}.json"))
    }

    #[test]
    fn every_format_version_loads_and_is_saved_as_the_current_one() {
        // Also fails when `FORMAT_VERSION` is raised without adding a fixture for it.
        for version in 0..=FORMAT_VERSION {
            let store = load(&fixture(version))
                .unwrap_or_else(|error| panic!("version {version} fixture: {error}"));
            assert!(!store.notes.is_empty(), "version {version}");
            // `serde_json::Value` is a parsed JSON document, like Python's `json.loads` result.
            let saved: serde_json::Value = serde_json::from_slice(&to_bytes(&store)).expect("json");
            assert_eq!(saved["version"], FORMAT_VERSION, "version {version}");
        }
    }

    #[test]
    fn the_current_format_is_saved_exactly_as_its_fixture() {
        // Renaming, removing or adding a field changes the format: this test then fails until
        // the format version is raised, the old fixture kept and a new one added.
        let path = fixture(FORMAT_VERSION);
        let bytes = fs::read(&path).expect("read fixture");
        let expected: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        let store = load(&path).expect("load");
        assert_eq!(serde_json::to_value(&store).expect("json"), expected);
    }

    #[test]
    fn the_example_in_the_format_document_is_a_current_notes_file() {
        // `include_str!` embeds the file into the test at compile time.
        let document = include_str!("../docs/notes-format.md");
        let example = document
            // No newlines in the markers: a Windows checkout may use `\r\n`, which JSON allows.
            .split_once("```json")
            .and_then(|(_, rest)| rest.split_once("```"))
            .map(|(json, _)| json)
            .expect("a json example");
        let store: NoteStore = serde_json::from_str(example).expect("valid notes file");
        let reparsed: serde_json::Value = serde_json::from_str(example).expect("json");
        assert_eq!(serde_json::to_value(&store).expect("json"), reparsed);
    }

    #[test]
    fn version_3_fields_are_read() {
        let store = load(&fixture(3)).expect("version 3 file");
        assert!(store.check_updates);
        assert_eq!(store.notes[2].color, crate::note::NoteColor::Midnight);
    }

    #[test]
    fn version_2_fields_are_read_and_version_3_fields_default() {
        let store = load(&fixture(2)).expect("version 2 file");

        assert!(!store.check_updates);
        assert_eq!(store.sort, crate::note::NoteSort::Title);
        let [planned, trashed, unedited] = &store.notes[..] else {
            panic!("expected 3 notes, found {}", store.notes.len());
        };
        assert!(planned.starred);
        assert_eq!(planned.modified, Some(Timestamp::from_secs(1_798_761_600)));
        assert_eq!(trashed.trashed, Some(Timestamp::from_secs(1_798_700_000)));
        assert!(unedited.modified.is_none() && unedited.always_on_top);
        assert_eq!(store.trash_len(), 1);
    }

    #[test]
    fn version_1_fields_are_read_and_version_2_fields_default() {
        let store = load(&fixture(1)).expect("version 1 file");

        assert_eq!(store.theme, crate::theme::AppTheme::DarkBlue);
        assert_eq!(store.notes.len(), 2);
        let first = &store.notes[0];
        assert!(first.text.starts_with("# Shopping") && first.open && first.always_on_top);
        // Fields added by version 2 read as their defaults.
        assert!(
            store
                .notes
                .iter()
                .all(|note| note.modified.is_none() && !note.starred && note.trashed.is_none())
        );
        assert_eq!(store.sort, crate::note::NoteSort::LastEdited);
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
        let saved = serde_json::to_value(&store).expect("serialize");
        assert_eq!(saved["version"], FORMAT_VERSION);
    }

    #[test]
    fn newer_format_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        let newer = FORMAT_VERSION + 1;
        fs::write(&path, format!(r#"{{"version":{newer}}}"#)).expect("write");
        assert!(matches!(
            load(&path),
            Err(StorageError::UnsupportedVersion { found, .. }) if found == newer
        ));
    }

    #[test]
    fn second_instance_is_refused_until_first_exits() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested").join(FILE_NAME);
        let first = lock_single_instance(&path).expect("first lock");
        assert!(matches!(
            lock_single_instance(&path),
            Err(StorageError::AlreadyRunning)
        ));
        drop(first);
        let _second = lock_single_instance(&path).expect("lock is free again");
    }

    #[test]
    fn legacy_dir_is_adopted_once() {
        let root = tempfile::tempdir().expect("temp dir");
        let dir = root.path().join(APP_DIR);
        let legacy = root.path().join(LEGACY_APP_DIR);

        // Nothing to adopt.
        assert_eq!(adopt_legacy_dir(dir.clone(), legacy.clone()), dir);
        assert!(!dir.exists());

        // Only the legacy folder exists: it is moved, notes included.
        fs::create_dir(&legacy).expect("legacy dir");
        fs::write(legacy.join(FILE_NAME), b"{}").expect("write");
        assert_eq!(adopt_legacy_dir(dir.clone(), legacy.clone()), dir);
        assert!(dir.join(FILE_NAME).exists());
        assert!(!legacy.exists());

        // Both exist: the current folder wins and the legacy one is left alone.
        fs::create_dir(&legacy).expect("legacy dir");
        assert_eq!(adopt_legacy_dir(dir.clone(), legacy.clone()), dir);
        assert!(legacy.exists());
    }

    #[test]
    fn data_dir_is_used_when_not_portable() {
        let root = tempfile::tempdir().expect("temp dir");
        let exe_dir = root.path().join("bin");
        let data_dir = root.path().join("data");
        let path = data_file_in(Some(&exe_dir), Some(data_dir.clone())).expect("path");
        assert_eq!(path, data_dir.join(APP_DIR).join(FILE_NAME));
    }

    #[test]
    fn portable_notes_are_recognized() {
        let exe_dir = Path::new("/apps/tack");
        let portable = exe_dir.join(PORTABLE_DIR).join(FILE_NAME);
        assert!(is_portable_in(&portable, Some(exe_dir)));
        assert!(!is_portable_in(&portable, None));
        let installed = Path::new("/home/a/.local/share/tack").join(FILE_NAME);
        assert!(!is_portable_in(&installed, Some(exe_dir)));
    }

    #[test]
    fn portable_dir_wins_and_legacy_portable_dir_is_adopted() {
        let root = tempfile::tempdir().expect("temp dir");
        let exe_dir = root.path();
        fs::create_dir(exe_dir.join(LEGACY_PORTABLE_DIR)).expect("legacy portable dir");
        let path = data_file_in(Some(exe_dir), None).expect("portable needs no data dir");
        assert_eq!(path, exe_dir.join(PORTABLE_DIR).join(FILE_NAME));
        assert!(!exe_dir.join(LEGACY_PORTABLE_DIR).exists());
    }

    #[test]
    fn missing_data_dir_is_an_error() {
        let root = tempfile::tempdir().expect("temp dir");
        assert!(matches!(
            data_file_in(Some(root.path()), None),
            Err(StorageError::NoDataDir)
        ));
    }
}
