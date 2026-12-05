//! Background saving: notes are written to disk on a dedicated thread so a slow disk never
//! stalls typing.
//!
//! The UI thread serializes a snapshot of the notes and sends the bytes over a channel. The
//! saver thread writes the newest snapshot it has and leaves the outcome where the UI thread
//! picks it up. Dropping the [`Saver`] waits for the last write, so nothing is lost on exit.
//! Before its first write of each day it also makes the daily backup (see [`crate::backup`]).

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use crate::backup;
use crate::note::{SECONDS_PER_DAY, Timestamp};
use crate::storage::{self, StorageError};

/// Outcome of the newest finished write, waiting to be picked up by the UI thread.
///
/// Only the newest outcome matters, so this is a single slot rather than a queue. A `Mutex`
/// (unlike a channel receiver) can be shared between threads, which the app state requires.
type ResultSlot = Arc<Mutex<Option<WriteResult>>>;

/// Outcome of one write.
type WriteResult = Result<(), StorageError>;

/// Hands notes to a background thread that writes them to the notes file.
#[derive(Debug)]
pub struct Saver {
    /// Snapshots to write. `None` once [`Saver::finish`] has closed the channel.
    snapshots: Option<Sender<Vec<u8>>>,
    /// Outcome of the newest finished write not yet picked up.
    result: ResultSlot,
    /// The saver thread, joined by [`Saver::finish`].
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    /// Start the saver thread.
    ///
    /// # Arguments
    ///
    /// * `path` - The notes file to write
    /// * `on_written` - Called on the saver thread after every write, e.g. to repaint the
    ///   window that shows save errors
    ///
    /// # Errors
    ///
    /// Returns an error if the operating system cannot start a thread.
    pub fn spawn(path: PathBuf, on_written: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        // An `mpsc` channel is a queue between threads: `Sender` on one side, `Receiver` on the
        // other. `move` hands `path`, the receiver, the slot and the callback to the new thread.
        let (snapshots, queued) = mpsc::channel::<Vec<u8>>();
        let result = ResultSlot::default();
        let report = Arc::clone(&result);
        let thread = thread::Builder::new()
            .name(String::from("tack-saver"))
            .spawn(move || {
                // Day (counted from 1970) of the last daily backup, so the backup folder is
                // only looked at once a day rather than on every save.
                let mut backed_up_day = None;
                // `recv` blocks until a snapshot arrives and fails once the sender is gone.
                while let Ok(oldest) = queued.recv() {
                    // Snapshots that queued up behind a slow write are outdated: keep the newest.
                    let newest = queued.try_iter().last().unwrap_or(oldest);
                    // Copy yesterday's file before it is overwritten for the first time today.
                    let now = Timestamp::now();
                    let today = now.secs() / SECONDS_PER_DAY;
                    let backup = if backed_up_day == Some(today) {
                        Ok(())
                    } else {
                        backup::back_up_daily(&path, &now.utc_date())
                            .map(|_| backed_up_day = Some(today))
                    };
                    // A failed backup is reported, but never stops the save itself.
                    let outcome = storage::write_atomic(&path, &newest).and(backup);
                    *lock(&report) = Some(outcome);
                    on_written();
                }
            })?;
        Ok(Self {
            snapshots: Some(snapshots),
            result,
            thread: Some(thread),
        })
    }

    /// Queue `bytes` to be written. Returns immediately.
    pub fn save(&self, bytes: Vec<u8>) {
        if let Some(snapshots) = &self.snapshots {
            // Fails only if the thread panicked; there is then nothing left to hand it to.
            let _ = snapshots.send(bytes);
        }
    }

    /// Outcome of the newest write finished since the last call, if any.
    pub fn latest_result(&self) -> Option<WriteResult> {
        lock(&self.result).take()
    }

    /// Wait until every queued snapshot is written and stop the thread.
    ///
    /// # Returns
    ///
    /// The outcome of the last write, or `None` if nothing was written since the last
    /// [`Saver::latest_result`]. Calling it again returns `None`.
    pub fn finish(&mut self) -> Option<WriteResult> {
        // Closing the channel ends the thread's loop once the queue is empty.
        self.snapshots = None;
        if let Some(thread) = self.thread.take() {
            // `join` fails only if the thread panicked; its writes are then lost.
            let _ = thread.join();
        }
        self.latest_result()
    }
}

/// Lock the result slot. A poisoned lock still holds a valid `Option`, so it is used as is.
fn lock(slot: &Mutex<Option<WriteResult>>) -> MutexGuard<'_, Option<WriteResult>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Saver {
    /// Never lose a queued save: wait for it, even when the app shuts down unexpectedly.
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn writes_the_last_snapshot_before_finishing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        let mut saver = Saver::spawn(path.clone(), || {}).expect("spawn");
        for index in 0..50 {
            saver.save(format!("{index}").into_bytes());
        }
        assert!(matches!(saver.finish(), Some(Ok(()))));
        assert_eq!(std::fs::read(&path).expect("read"), b"49");
    }

    #[test]
    fn first_write_of_the_day_backs_up_the_old_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        std::fs::write(&path, b"old").expect("write");
        let mut saver = Saver::spawn(path.clone(), || {}).expect("spawn");
        saver.save(b"new".to_vec());
        saver.save(b"newer".to_vec());
        assert!(matches!(saver.finish(), Some(Ok(()))));

        let backups = backup::list(&path).expect("list");
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0].path).expect("backup"), b"old");
        assert_eq!(std::fs::read(&path).expect("notes"), b"newer");
    }

    #[test]
    fn reports_write_errors() {
        let dir = tempfile::tempdir().expect("temp dir");
        // A directory where the file should be cannot be replaced by a file.
        let path = dir.path().join("notes.json");
        std::fs::create_dir(&path).expect("dir");
        let mut saver = Saver::spawn(path, || {}).expect("spawn");
        saver.save(b"{}".to_vec());
        assert!(matches!(saver.finish(), Some(Err(StorageError::Io { .. }))));
    }

    #[test]
    fn calls_back_after_each_write() {
        let dir = tempfile::tempdir().expect("temp dir");
        let written = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&written);
        let mut saver = Saver::spawn(dir.path().join("notes.json"), move || {
            counter.fetch_add(1, Ordering::Relaxed);
        })
        .expect("spawn");
        saver.save(b"{}".to_vec());
        saver.finish();
        assert_eq!(written.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn finishing_without_saves_writes_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        let mut saver = Saver::spawn(path.clone(), || {}).expect("spawn");
        assert!(saver.finish().is_none());
        // Saving after finishing is ignored instead of panicking.
        saver.save(b"{}".to_vec());
        assert!(saver.finish().is_none());
        assert!(!path.exists());
    }
}
