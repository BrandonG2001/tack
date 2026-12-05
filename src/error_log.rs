//! A small error log, `tack.log`, next to the notes file.
//!
//! It records what went wrong (a failed save, a missing tray, a crash) with the time, so a
//! problem can be looked into after its message has left the screen. It never holds note text:
//! messages name files and errors, and a crash is logged by its place in the code only.
//!
//! When the log grows past [`MAX_LOG_BYTES`] it is renamed to `tack.log.old`, replacing the
//! previous one, so the two files together never take more than twice that.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};

use crate::note::Timestamp;

/// File name of the log, next to the notes file.
pub const LOG_FILE_NAME: &str = "tack.log";

/// Size at which the log is set aside and a new one started.
pub const MAX_LOG_BYTES: u64 = 64 * 1024;

/// Appends timestamped lines to the error log. Writing is best effort: a log that cannot be
/// written is skipped, since there is nowhere left to report that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorLog {
    /// The log file.
    path: PathBuf,
}

impl ErrorLog {
    /// The log that belongs with the notes file at `notes`.
    #[must_use]
    pub fn beside(notes: &Path) -> Self {
        Self::at(notes.with_file_name(LOG_FILE_NAME))
    }

    /// A log written to `path`.
    #[must_use]
    pub const fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// Where the log is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append `message` with the current time.
    ///
    /// # Arguments
    ///
    /// * `message` - What went wrong; must never contain note text
    pub fn record(&self, message: &str) {
        self.record_at(Timestamp::now(), message);
    }

    /// Append `message` as happening at `time`, first setting a full log aside.
    fn record_at(&self, time: Timestamp, message: &str) {
        let full = fs::metadata(&self.path).is_ok_and(|file| file.len() >= MAX_LOG_BYTES);
        if full {
            // `rename` replaces an older `tack.log.old` on Windows and Linux alike.
            let _ = fs::rename(&self.path, self.path.with_extension("log.old"));
        }
        // One line per entry, so a message's own line breaks become spaces.
        let line = format!("{} {}\n", time.utc_date_time(), message.replace('\n', " "));
        // `append` adds to the end of the file, creating it if needed, like Python's "a" mode.
        // A failure is ignored: logging is best effort, as documented on the type.
        let _ = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut file| file.write_all(line.as_bytes()));
    }

    /// Record a crash by where it happened in the code, never by its message: a panic
    /// message can quote the text being edited.
    pub fn record_panic(&self, info: &PanicHookInfo<'_>) {
        let place = info.location().map_or_else(
            || String::from("an unknown place"),
            |location| format!("{}:{}", location.file(), location.line()),
        );
        self.record(&format!("Tack crashed at {place}."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_timestamped_lines_next_to_the_notes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let log = ErrorLog::beside(&dir.path().join("notes.json"));
        assert_eq!(log.path(), dir.path().join(LOG_FILE_NAME));

        log.record_at(Timestamp::from_secs(0), "Could not save notes:\ndisk full");
        log.record_at(Timestamp::from_secs(61), "second");

        let text = fs::read_to_string(log.path()).expect("log");
        assert_eq!(
            text,
            "1970-01-01 00:00:00 UTC Could not save notes: disk full\n\
             1970-01-01 00:01:01 UTC second\n"
        );
    }

    #[test]
    fn a_full_log_is_set_aside() {
        let dir = tempfile::tempdir().expect("temp dir");
        let log = ErrorLog::at(dir.path().join(LOG_FILE_NAME));
        let full = vec![b'x'; usize::try_from(MAX_LOG_BYTES).expect("fits")];
        fs::write(log.path(), &full).expect("write");

        log.record_at(Timestamp::from_secs(0), "fresh");

        let old = fs::read(dir.path().join("tack.log.old")).expect("old log");
        assert_eq!(old, full);
        let text = fs::read_to_string(log.path()).expect("log");
        assert_eq!(text, "1970-01-01 00:00:00 UTC fresh\n");
    }

    #[test]
    fn an_unwritable_log_is_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        // A folder where the file should be cannot be opened for writing.
        let log = ErrorLog::at(dir.path().to_path_buf());
        log.record("nowhere to go");
        assert!(dir.path().is_dir());
    }
}
