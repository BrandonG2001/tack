# Performance budgets

Tack should feel instant and stay small. These are the limits a release must stay within, how
to check them, and the latest figures. Check them before each release (step 1 of
[Releasing](../README.md#releasing)); a release that goes over a budget needs a fix or a
written reason to raise it here.

## Budgets

| Measure                                   | Budget            | Checked by                |
|-------------------------------------------|-------------------|---------------------------|
| Key press to drawn frame, 1 KB note       | 2 ms              | `tests/budgets.rs`        |
| Key press to drawn frame, 100 KB note     | 16 ms (one frame at 60 Hz) | `tests/budgets.rs` |
| Key press to drawn frame, 1 MB note       | 100 ms            | `tests/budgets.rs`        |
| Load a notes file with a 1 MB note        | 20 ms             | `tests/budgets.rs`        |
| Autosave a 1 MB note (with flush)         | 50 ms             | `tests/budgets.rs`        |
| Start to first window                     | 1 s               | `scripts/measure-app.*`   |
| Memory, list window only                  | 80 MB             | `scripts/measure-app.*`   |
| Memory added by each open note window     | 2 MB              | `scripts/measure-app.*`   |
| CPU used while idle for 5 s               | 50 ms             | `scripts/measure-app.*`   |
| Program size                              | 8 MB Windows, 13 MB Linux | `scripts/measure-app.*` |

"Key press to drawn frame" is all the CPU work between a key press and the GPU drawing it:
the editor's styling, egui's layout of the whole note and the tessellation into triangles. It
runs Tack's real note editor in a windowless egui context, so it needs no display. Memory is
private memory in RAM (Task Manager's "Memory" column on Windows, `RssAnon` on Linux), which
leaves out shared libraries but includes the graphics driver's own allocations.

## Checking

Timings mean nothing in a debug build, so both checks use the release build.

```sh
cargo test --release --test budgets -- --ignored --nocapture   # typing, loading, saving
cargo build --release
pwsh scripts/measure-app.ps1      # Windows: startup, memory, idle CPU, size
scripts/measure-app.sh            # Linux (needs xdotool; runs Tack under X11)
```

The budget tests are skipped by a plain `cargo test` and refuse to run unoptimized. Each times
an operation 21 times and compares the median with the budget. The scripts start a throwaway
portable copy of Tack with 20 generated notes, first with none open and then with 10 open, so
your own notes and settings are never touched. They exit with 1 if anything is over budget.

`cargo bench` times the same operations, and their parts, in more detail (see the
[README](../README.md#benchmarks)).

## Latest figures

Measured on 2026-12-05 with an Intel Core i5-13600K. "Linux" is Ubuntu 26.04 under WSLg.

| Measure                               | Windows 11 | Linux     |
|---------------------------------------|------------|-----------|
| Key press, 1 KB note                  | 0.06 ms    | 0.05 ms   |
| Key press, 100 KB note                | 5.7 ms     | 3.1 ms    |
| Key press, 1 MB note                  | 56 ms      | 49 ms     |
| Load, 1 MB note                       | 1.4 ms     | 0.5 ms    |
| Autosave, 1 MB note                   | 2.5 ms     | 0.7 ms    |
| Start to first window                 | 233 ms     | 60-160 ms |
| Memory, list window only              | 69.5 MB    | 33.7 MB   |
| Memory per open note window           | 0.96 MB    | 0.48 MB   |
| CPU while idle for 5 s                | 0 ms       | 20 ms     |
| Program size                          | 6.76 MB    | 11.1 MB   |

Typing in a 1 MB note is well within its budget but not instant. Most of the time goes to
egui laying out every glyph of the note again after each edit; Tack's own styling pass is
about a quarter of it. Notes that big are rare, and the budget is there to catch a change
that makes it worse.
