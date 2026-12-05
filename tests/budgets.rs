//! Performance budgets for typing, loading and saving: see `docs/performance.md`.
//!
//! Timings mean nothing in a debug build, so these tests are `#[ignore]`d (skipped by a plain
//! `cargo test`) and refuse to run unoptimized. Check them before a release with
//!
//! ```text
//! cargo test --release --test budgets -- --ignored
//! ```

use std::time::{Duration, Instant};

use tack::storage;

use support::{NoteWindow, note_text, store_with_note};

// The note text and the windowless note window of the benchmarks, so both measure the same.
#[path = "../benches/support.rs"]
mod support;

/// How many times each operation is timed; the median is compared with the budget.
const RUNS: usize = 21;

/// The median time of `RUNS` calls of `operation`, after one untimed call to warm up.
fn median_time(mut operation: impl FnMut()) -> Duration {
    // Fail with a clear message instead of a misleading time. `cfg!` is true or false when
    // compiling, like Python's `__debug__`.
    if cfg!(debug_assertions) {
        panic!("performance budgets need an optimized build: add --release");
    }
    operation();
    // `map(|_| ...)` runs the closure once per number; the numbers themselves are unused.
    let mut times: Vec<Duration> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            operation();
            start.elapsed()
        })
        .collect();
    times.sort_unstable();
    times[RUNS / 2]
}

/// Assert that the median of `operation` is within `budget_ms`, printing the figure either way.
fn assert_within(name: &str, budget_ms: u64, operation: impl FnMut()) {
    let median = median_time(operation);
    // Shown with `--nocapture`, to update the figures in docs/performance.md.
    println!("{name}: {median:.2?} (budget {budget_ms} ms)");
    assert!(
        median <= Duration::from_millis(budget_ms),
        "{name} took {median:.2?}, over its budget of {budget_ms} ms"
    );
}

/// Time a key press in a note of `size` bytes against `budget_ms`.
fn assert_keystroke_within(size: usize, budget_ms: u64) {
    let mut window = NoteWindow::new(&note_text(size));
    let before = window.type_char();
    assert_within(
        &format!("keystroke in a {size} byte note"),
        budget_ms,
        || {
            window.type_char();
        },
    );
    // One character per frame, or the frames timed did not type anything.
    assert_eq!(window.type_char(), before + RUNS + 2);
}

#[test]
#[ignore = "timing: run with --release -- --ignored"]
fn a_keystroke_in_a_1_kb_note_takes_at_most_2_ms() {
    assert_keystroke_within(1 << 10, 2);
}

#[test]
#[ignore = "timing: run with --release -- --ignored"]
fn a_keystroke_in_a_100_kb_note_takes_at_most_16_ms() {
    assert_keystroke_within(100 << 10, 16);
}

#[test]
#[ignore = "timing: run with --release -- --ignored"]
fn a_keystroke_in_a_1_mb_note_takes_at_most_100_ms() {
    assert_keystroke_within(1 << 20, 100);
}

#[test]
#[ignore = "timing: run with --release -- --ignored"]
fn loading_a_1_mb_note_takes_at_most_20_ms() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("notes.json");
    storage::save(&path, &store_with_note(&note_text(1 << 20))).expect("save");
    assert_within("loading a 1 MB note", 20, || {
        storage::load(&path).expect("load");
    });
}

#[test]
#[ignore = "timing: run with --release -- --ignored"]
fn saving_a_1_mb_note_takes_at_most_50_ms() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("notes.json");
    let store = store_with_note(&note_text(1 << 20));
    assert_within("saving a 1 MB note", 50, || {
        storage::save(&path, &store).expect("save");
    });
}
