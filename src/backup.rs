//! Daily backups of the notes file, kept in a `backups` folder next to it.
//!
//! Before the first save of each day the current notes file is copied to
//! `backups/notes-YYYY-MM-DD.json` (dates in UTC), and only the newest [`KEEP_BACKUPS`] copies
//! are kept. Restoring a backup first saves the current notes as
//! `backups/notes-before-restore.json`, so a restore can itself be undone.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::note::NoteStore;
use crate::storage::{self, StorageError, io_error};

/// Folder next to the notes file that holds the backups.
const BACKUP_DIR: &str = "backups";

/// How many daily backups are kept.
pub const KEEP_BACKUPS: usize = 7;

/// Start and end of a daily backup's file name, around its `YYYY-MM-DD` date.
const PREFIX: &str = "notes-";
const SUFFIX: &str = ".json";

/// File the notes are saved to just before a backup replaces them.
const BEFORE_RESTORE: &str = "notes-before-restore.json";

/// One daily backup file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    /// The day it was made, as `YYYY-MM-DD` (UTC).
    pub date: String,
    /// Where it is.
    pub path: PathBuf,
}

/// The backup folder for the notes file at `notes`.
fn backup_dir(notes: &Path) -> PathBuf {
    notes.with_file_name(BACKUP_DIR)
}

/// The `YYYY-MM-DD` date in a daily backup's file name, or `None` for any other file.
fn backup_date(file_name: &str) -> Option<&str> {
    let date = file_name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let is_date = date.len() == 10
        && date.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    is_date.then_some(date)
}

/// Copy the notes file into the backup folder if there is no backup for `today` yet, then
/// delete all but the newest [`KEEP_BACKUPS`] backups.
///
/// # Arguments
///
/// * `notes` - The notes file
/// * `today` - The current date, from [`crate::note::Timestamp::utc_date`]
///
/// # Returns
///
/// `true` if a backup was made; `false` if today's exists or there is no notes file yet.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the folder cannot be read or a file cannot be copied or
/// deleted.
pub fn back_up_daily(notes: &Path, today: &str) -> Result<bool, StorageError> {
    if !notes.exists() {
        return Ok(false);
    }
    let dir = backup_dir(notes);
    let target = dir.join(format!("{PREFIX}{today}{SUFFIX}"));
    if target.exists() {
        return Ok(false);
    }
    fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    fs::copy(notes, &target).map_err(io_error(&target))?;
    // `skip` passes over the newest backups; whatever follows is deleted.
    for old in list(notes)?.into_iter().skip(KEEP_BACKUPS) {
        fs::remove_file(&old.path).map_err(io_error(&old.path))?;
    }
    Ok(true)
}

/// The daily backups of the notes file at `notes`, newest first.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the backup folder exists but cannot be read.
pub fn list(notes: &Path) -> Result<Vec<Backup>, StorageError> {
    let dir = backup_dir(notes);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(&dir)(error)),
    };
    let mut backups: Vec<Backup> = entries
        // Entries that cannot be read are skipped: they cannot be restored anyway.
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let date = backup_date(name.to_str()?)?.to_owned();
            Some(Backup {
                date,
                path: entry.path(),
            })
        })
        .collect();
    // ISO dates sort like text; `b` before `a` puts the newest first.
    backups.sort_unstable_by(|a, b| b.date.cmp(&a.date));
    Ok(backups)
}

/// Read a backup to replace the current notes, first saving the current notes file as
/// `notes-before-restore.json` in the backup folder.
///
/// # Arguments
///
/// * `notes` - The notes file
/// * `backup` - The backup to read
///
/// # Returns
///
/// The notes in the backup, upgraded to the current format. Saving them is up to the caller.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the current notes cannot be copied, or any error of
/// [`storage::load`] for the backup.
pub fn restore(notes: &Path, backup: &Backup) -> Result<NoteStore, StorageError> {
    let store = storage::load(&backup.path)?;
    if notes.exists() {
        let saved = backup_dir(notes).join(BEFORE_RESTORE);
        fs::copy(notes, &saved).map_err(io_error(&saved))?;
    }
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A notes file holding `text`, in a fresh temporary folder.
    fn notes_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("temp dir");
        let notes = dir.path().join("notes.json");
        fs::write(&notes, text).expect("write notes");
        (dir, notes)
    }

    #[test]
    fn only_dated_backup_names_are_recognized() {
        assert_eq!(backup_date("notes-2026-12-04.json"), Some("2026-12-04"));
        assert_eq!(backup_date(BEFORE_RESTORE), None);
        assert_eq!(backup_date("notes-2026-1-04.json"), None);
        assert_eq!(backup_date("other-2026-12-04.json"), None);
    }

    #[test]
    fn one_backup_per_day_and_only_the_newest_are_kept() {
        let (_dir, notes) = notes_file("{}");
        assert!(back_up_daily(&notes, "2026-12-01").expect("backup"));
        assert!(!back_up_daily(&notes, "2026-12-01").expect("same day"));
        for day in 2..=9 {
            back_up_daily(&notes, &format!("2026-12-{day:02}")).expect("backup");
        }
        let dates: Vec<String> = list(&notes)
            .expect("list")
            .into_iter()
            .map(|b| b.date)
            .collect();
        assert_eq!(dates.len(), KEEP_BACKUPS);
        assert_eq!(dates.first().map(String::as_str), Some("2026-12-09"));
        assert_eq!(dates.last().map(String::as_str), Some("2026-12-03"));
    }

    #[test]
    fn nothing_to_back_up_before_the_first_save() {
        let dir = tempfile::tempdir().expect("temp dir");
        let notes = dir.path().join("notes.json");
        assert!(!back_up_daily(&notes, "2026-12-01").expect("no file"));
        assert!(list(&notes).expect("no folder").is_empty());
    }

    #[test]
    fn restore_reads_the_backup_and_keeps_the_current_notes() {
        let (_dir, notes) = notes_file("{}");
        back_up_daily(&notes, "2026-12-01").expect("backup");
        let mut current = NoteStore::default();
        current.create_note();
        storage::save(&notes, &current).expect("save");

        let backup = &list(&notes).expect("list")[0];
        let restored = restore(&notes, backup).expect("restore");

        assert!(restored.notes.is_empty());
        let kept = storage::load(&backup_dir(&notes).join(BEFORE_RESTORE)).expect("kept");
        assert_eq!(kept, current);
    }
}
