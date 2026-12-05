//! Benchmarks for the work done on every keystroke (the whole frame, and its parts: styling,
//! list normalization, formatting toggles), on every autosave and at startup (loading), on
//! notes of 1 KB, 100 KB and 1 MB, plus sorting the list window for 1,000 notes.
//!
//! Run with `cargo bench`. Under `cargo test --all-targets` each benchmark runs once as a test.

use std::hint::black_box;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use tack::editing::{self, Selection};
use tack::markup::{self, InlineStyle};
use tack::note::{NoteSort, NoteStore, Timestamp};
use tack::storage;
use tack::theme::AppTheme;

use support::{NoteWindow, note_text, store_with_note};

// Shared with the performance budgets, `tests/budgets.rs`.
mod support;

/// Note sizes to benchmark, in bytes, with their display names.
const SIZES: [(usize, &str); 3] = [(1 << 10, "1KB"), (100 << 10, "100KB"), (1 << 20, "1MB")];

/// Wrap width used for layout, in points (a typical note window).
const WRAP_WIDTH: f32 = 280.0;

/// Run `bench` once per note size inside a group named `name`, reporting bytes per second.
fn per_size(c: &mut Criterion, name: &str, mut bench: impl FnMut(&mut criterion::Bencher, &str)) {
    let mut group = c.benchmark_group(name);
    for (size, label) in SIZES {
        let text = note_text(size);
        // `as u64` widens the byte count; it always fits.
        group.throughput(Throughput::Bytes(text.len() as u64));
        group.bench_with_input(
            BenchmarkId::from_parameter(label),
            text.as_str(),
            |b, text| {
                bench(b, text);
            },
        );
    }
    group.finish();
}

/// Styling the whole note, which runs whenever its text or the cursor line changes.
fn bench_layout(c: &mut Criterion) {
    let theme = AppTheme::Dark.markup_theme(None);
    per_size(c, "layout_job", |b, text| {
        b.iter(|| markup::layout_job(black_box(text), &theme, Some(0..40), WRAP_WIDTH));
    });
}

/// List normalization after an edit that needs no changes: the path taken on most keystrokes.
fn bench_normalize_lists(c: &mut Criterion) {
    per_size(c, "normalize_lists", |b, text| {
        let mut text = text.to_owned();
        b.iter(|| editing::normalize_lists(black_box(&mut text), Selection::caret(0)));
    });
}

/// Bolding the whole note, the most text an inline toggle can touch.
fn bench_toggle_inline(c: &mut Criterion) {
    per_size(c, "toggle_inline", |b, text| {
        let selection = Selection::new(0, text.len());
        // The toggle edits its input, so each run gets a fresh copy made outside the timing.
        b.iter_batched_ref(
            || text.to_owned(),
            |text| editing::toggle_inline(text, selection, InlineStyle::Bold),
            BatchSize::LargeInput,
        );
    });
}

/// Autosave: serialize, write, flush to disk and rename.
fn bench_save(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("notes.json");
    per_size(c, "storage_save", |b, text| {
        let store = store_with_note(text);
        b.iter(|| storage::save(&path, black_box(&store)).expect("save"));
    });
}

/// Reading and parsing the notes file, as at startup.
fn bench_load(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("notes.json");
    per_size(c, "storage_load", |b, text| {
        storage::save(&path, &store_with_note(text)).expect("save");
        b.iter(|| storage::load(black_box(&path)).expect("load"));
    });
}

/// A key press in a note window: one whole frame, see [`NoteWindow::type_char`].
fn bench_keystroke_frame(c: &mut Criterion) {
    per_size(c, "keystroke_frame", |b, text| {
        let mut window = NoteWindow::new(text);
        b.iter(|| window.type_char());
    });
}

/// Building the list window's sorted list, which runs whenever the list window repaints.
fn bench_listed(c: &mut Criterion) {
    let mut group = c.benchmark_group("listed_1000_notes");
    let mut store = NoteStore::default();
    for index in 0..1000_u64 {
        let id = store.create_note();
        if let Some(note) = store.get_mut(id) {
            // Varied first lines and every 7th note starred, so the sort has real work to do.
            note.text = format!("**Note {}** about item {index}\nbody", index * 7919 % 1000);
            note.starred = index % 7 == 0;
            note.modified = Some(Timestamp::from_secs(index * 7919 % 1000));
        }
    }
    for sort in NoteSort::ALL {
        store.sort = sort;
        group.bench_function(sort.label(), |b| b.iter(|| black_box(&store).listed("")));
    }
    group.finish();
}

criterion_group! {
    name = benches;
    // Saving waits for the disk, so fewer samples keep the run short.
    config = Criterion::default().sample_size(20);
    targets = bench_keystroke_frame, bench_layout, bench_normalize_lists, bench_toggle_inline,
        bench_save, bench_load, bench_listed
}
criterion_main!(benches);
