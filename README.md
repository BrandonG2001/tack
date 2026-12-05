# Tack

<img src="assets/icon.png" alt="Tack icon" width="96" align="right">

A minimal, fast, memory-efficient sticky notes app written in Rust with
[egui](https://github.com/emilk/egui). Each note is its own small native window with rich-text
formatting, bulleted and numbered lists, colors, and an optional "always on top" pin.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/overview-light.png">
  <img src="docs/images/overview-dark.png" alt="The Tack list window next to three notes: a
    yellow note with bold, italic, underlined and struck-through text, lists and a link; a
    Midnight checklist; and a short green note">
</picture>

## Features

- **Rich text**: bold, italic, underline, strikethrough, inline code, headings, and links.
  Ctrl+click a link to open it in your browser.
- **Lists**: bulleted lists, numbered lists and checklists, with automatic continuation on
  Enter, nesting with Tab / Shift+Tab, and automatic renumbering.
- **One window per note**: each note window repaints independently and only on input, so idle
  CPU usage is zero.
- **Autosave**: changes are written to disk atomically about half a second after you type, on a
  background thread so a slow disk never interrupts typing.
- **Tray icon**: create a note, show or hide every window, or quit from the system tray.
- **Start with the computer** (optional): Tack starts hidden in the tray when you sign in.
- **Themes**: Dark (default), Light, Dark blue, and Gray.
- **Zoom**: Ctrl+scroll wheel (or Ctrl+Plus / Ctrl+Minus) in any window.
- **Portable mode**: keep the notes next to the executable (see below).
- **Safe storage**: saves are flushed to disk before replacing the notes file, and only one
  copy of the app can run at a time, so two copies never overwrite each other's notes. If Tack
  ever crashes, it saves what you typed just before the crash on the way out.

## Installing

Each [release](https://github.com/BrandonG2001/tack/releases) has, for Windows x64, Linux x64
and Linux ARM64:

| File                    | What it is                                                     |
|-------------------------|----------------------------------------------------------------|
| `*-windows-x64.msi`     | Windows installer. Installs for you only, without administrator rights, to `%LOCALAPPDATA%\Programs\Tack` with a Start menu shortcut. |
| `*.deb`                 | Debian/Ubuntu package: `sudo apt install ./tack-*.deb`. Adds Tack to the application menu. |
| `*.AppImage`            | Runs on most Linux distributions without installing: make it executable and start it. |
| `*.zip`, `*.tar.gz`     | Portable archives: the program and its documents (see [Portable package](#portable-package)). |

Uninstalling keeps your notes. Turn off **Start with computer** first if it is on, as the
startup entry is the app's own and an uninstaller leaves it in place. An AppImage started at
sign-in is started from where it is, so keep it in one place (moving it updates the entry the
next time it runs). Each file's checksum is in `SHA256SUMS.txt`.

## User guide

### Getting started

Start Tack and the small **Tack** window opens: the list of your notes. Click **+ New note**
(or press **Ctrl+N**) and a note window opens, ready for typing. There is no Save button:
every change is written to disk about half a second after you type.

Close a note's window when you are done with it. The note stays in the list, and clicking its
title opens it again where it was. A note closed with no text in it is deleted.

### Note windows

Each note is its own window, which you can move and resize anywhere; Tack remembers where it
was. The window title is the note's first line. The toolbar along the top has:

- **B**, **I**, **U**, **S**, **&lt;/&gt;**, **•**, **1.** and **[ ]**: bold, italic, underline,
  strikethrough, inline code, bulleted list, numbered list and checklist (see
  [Formatting](#formatting)). Hover over a button to see its shortcut.
- **Color**: the note's color, shown in its toolbar. Yellow, Green, Pink, Purple, Blue and
  Gray, plus Charcoal and Midnight for dark themes.
- **Pin**: keep the note above other windows.

**Ctrl+scroll** (or **Ctrl+Plus** / **Ctrl+Minus**) zooms every Tack window at once, and
**Ctrl+0** goes back to normal size.

### Formatting

Notes are stored as plain text using a small Markdown-like syntax. The markers are hidden
except on the line containing the cursor, so notes read like rich text.

| Format         | Shortcut         | Syntax              |
|----------------|------------------|---------------------|
| Bold           | Ctrl+B           | `**text**`          |
| Italic         | Ctrl+I           | `*text*`            |
| Underline      | Ctrl+U           | `__text__`          |
| Strikethrough  | Ctrl+Shift+X     | `~~text~~`          |
| Inline code    | Ctrl+E           | `` `text` ``        |
| Bulleted list  | Ctrl+Shift+L     | start a line with `- ` or `* ` |
| Numbered list  | Ctrl+Shift+O     | start a line with `1. ` |
| Checklist      | Ctrl+Shift+C     | start a line with `[ ] ` or `- [ ] ` |
| Heading        |                  | `# `, `## `, `### ` |
| Link           |                  | `https://...` or `http://...`; Ctrl+click to open |

Each toolbar button toggles its format on the selection. With nothing selected, it inserts
a marker pair and places the cursor between the markers; at the end of text in that format,
it steps past the closing marker, so **Ctrl+B**, a word and **Ctrl+B** again ends the bold.

In a list:

- **Enter** continues the list (numbers increase automatically).
- **Enter** on an empty item outdents it, or ends the list at the top level.
- **Tab** / **Shift+Tab** indent and outdent the selected items.
- Click a checklist box to check or uncheck it. Checked items are struck through, and are
  stored as `[x] `.

### The list window

- **Search notes** shows only the notes containing what you type (case is ignored).
- The picker next to it sorts the list by **Last edited** (the default), **Title**, **Color**
  or **Created** (creation order). **Star** keeps a note at the top whatever the order.
  Hover over a note to see when it was last edited.
- The theme picker at the top switches every window between **Dark** (the default),
  **Light**, **Dark blue** and **Gray**.
- **Gather** moves every open note next to the list window, which brings back notes left
  off-screen after unplugging a monitor.
- **Delete** moves a note to the trash, with an **Undo** link right after.

Along the bottom:

- **Settings** shows the version, the notes folder (with an **Open** button, and whether
  portable mode is on), where the error log is, the two settings below and every keyboard
  shortcut. Click it again, or press Escape, to go back to the notes.
- **Trash (N)** lists deleted notes, to **Restore** them or delete them for good (**Delete**,
  then **Confirm**; **Empty trash** works the same way). Notes are deleted for good 30 days
  after they were trashed. The trash also restores a daily backup (see
  [Where notes are stored](#where-notes-are-stored)).
- **Export** saves every note as a Markdown file in a new `Tack export` folder in your
  Documents folder. Underline becomes `<u>...</u>`, since Markdown has no underline syntax.

To import notes, drop `.md`, `.markdown` or `.txt` files on any Tack window: each becomes a
(closed) note, with the export conversions undone and Markdown `__bold__` read as bold.

### The tray

The **tray icon** menu has **New note**, **Show notes**, **Hide notes** and **Quit**; clicking
the icon itself shows the notes again. Closing the list window hides every window and keeps
Tack running in the tray; use **Quit** to exit. Hidden notes stay open and come back where
they were. Minimizing the list window also sends it to the tray instead of the taskbar,
leaving the note windows where they are. (Wayland does not tell apps that a window was
minimized, so there it stays in the taskbar.)

On Linux the icon needs a StatusNotifierItem tray, which KDE, Xfce, Cinnamon and most panels
provide; on GNOME, install the AppIndicator extension. Without a tray, closing the list window
quits.

### Keyboard

The list window works from the keyboard alone: **Tab** moves between the controls, and every
control has a name for screen readers, which the tests check in every view. Screen readers
cannot read the note windows yet, as the GUI library connects them to the list window only.

| Action                                  | Keys                                 |
|-----------------------------------------|--------------------------------------|
| New note                                | Ctrl+N                               |
| From the search box to the first note   | Down                                 |
| Next / previous note in the list        | Down / Up                            |
| Open the focused note                   | Enter                                |
| Move the focused note to the trash      | Delete (focus moves to the next note) |
| Leave Trash or Settings                 | Escape                               |
| Format text, make lists                 | See [Formatting](#formatting)        |
| Indent / outdent a list item            | Tab / Shift+Tab                      |
| Open a link                             | Ctrl+click                           |
| Zoom                                    | Ctrl+scroll, Ctrl+Plus / Ctrl+Minus  |
| Reset the zoom                          | Ctrl+0                               |

### Settings

Tick **Start with computer** in Settings to have Tack start in the tray when you sign in. On
Windows this adds a `Tack` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`;
on Linux it writes `~/.config/autostart/tack.desktop`. If Tack has moved since, it points the
entry at its new place when it starts. While the copy the entry names still exists, other
copies (a portable one, say) leave the entry alone and show the setting as off. Running
`tack --hidden` yourself starts with every window hidden, unless there is no tray to bring
them back from.

Tick **Check for updates** in Settings (off until you turn it on) to have Tack ask GitHub for
the latest release when it starts and once a day after. When there is a newer one, the list
window shows it with a **Download** link to its release page; Tack never downloads or
installs anything itself. The request is an ordinary HTTPS `GET` of a public page that
carries nothing about you or your notes, made with the system's `curl` (or `wget` on Linux),
so it follows the system's proxy settings. A failed check is only written to the log.

## Where notes are stored

| Mode     | Location                                                   |
|----------|------------------------------------------------------------|
| Windows  | `%APPDATA%\tack\notes.json`                                |
| Linux    | `~/.local/share/tack/notes.json`                           |
| Portable | `tack_data/notes.json` next to the executable              |

Portable mode turns on automatically when a folder named `tack_data` exists next to the
executable. Folders from before the rename to Tack (`sticky_notes`, `sticky_notes_data`) are
moved to the new names automatically on first start. If the notes file is ever corrupt, the
app moves it to `notes.json.corrupt` and starts fresh instead of overwriting it. The file
format is documented in [docs/notes-format.md](docs/notes-format.md).

Once a day, before the first save, the notes file is copied to
`backups/notes-YYYY-MM-DD.json` next to it (dates in UTC), and the newest 7 copies are kept.
To go back to one, open **Trash**, pick the date under **Backup** and click **Restore**, then
**Confirm**. The notes it replaces are saved as `backups/notes-before-restore.json` first.

Errors (a failed save, a missing tray icon, a crash) are also written to `tack.log` next to
the notes file, with the time in UTC. It never contains note text, and it is limited to
64 KB plus one older `tack.log.old`.

## Building

Requires Rust 1.95 or newer.

```sh
cargo build --release
```

The binary is written to `target/release/tack` (or `tack.exe` on Windows, with the icon embedded).

On Linux (x86-64 or ARM64), install the windowing and OpenGL development packages first,
for example on Debian/Ubuntu:

```sh
sudo apt install libxkbcommon-dev libwayland-dev libgl1-mesa-dev libx11-dev
```

On Linux, notes use the desktop's sans-serif font as fontconfig (`fc-match`) picks it, when
it has a separate bold face. Otherwise Tack looks for DejaVu Sans, Noto Sans or Liberation Sans
in `~/.local/share/fonts`, `~/.fonts`, `/usr/local/share/fonts` and `/usr/share/fonts`. Without
any of them, bold text is shown with a brighter color instead.

### Portable package

To make a portable copy, put the release binary in a folder together with an empty
`tack_data` folder:

```text
tack/
    tack.exe
    tack_data/
```

## Development

```sh
cargo test                                  # unit, GUI (egui_kittest), property and doc tests
PROPTEST_CASES=100000 cargo test --release --test text_properties   # a deeper property run
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo bench                                 # criterion benchmarks
cargo test --release --test budgets -- --ignored   # performance budgets
```

CI runs the same checks on Windows x64, Linux x64 and Linux ARM64 for every push.

### Releasing

1. Check the performance budgets in [docs/performance.md](docs/performance.md): the budget
   tests and `scripts/measure-app.ps1` / `scripts/measure-app.sh`.
2. Set `version` in `Cargo.toml` and move the `[Unreleased]` notes in `CHANGELOG.md` under a
   heading for that version. Commit and push.
3. Run the [release test checklist](docs/release-checklist.md) on the packages CI built for
   that commit.
4. Tag and push: `git tag v1.0.0 && git push origin v1.0.0`. A tag with a suffix, such as
   `v1.0.0-rc.1`, is published as a pre-release, which the update check does not offer.

The release workflow checks that the tag matches `Cargo.toml`, builds Windows x64, Linux x64
and Linux ARM64 archives and installers (`.github/workflows/package.yml`, which CI also runs),
and publishes them as a GitHub release with a `SHA256SUMS.txt` file and that version's
changelog section as the notes. The Linux binaries are built on Ubuntu 22.04 and run on any
distribution with glibc 2.35 or newer.

The installers can also be built locally after `cargo build --release`:
`packaging/build-msi.sh tack.msi` needs WiX 5 (`dotnet tool install --global wix --version
5.0.2`), and `packaging/build-linux.sh tack` (making `tack.deb` and `tack.AppImage`) needs
`cargo-deb` and `curl`. The AppImage tools it downloads are pinned and checked by SHA-256.

### Benchmarks

`cargo bench` times the work done per keystroke, per autosave and at startup on notes of
1 KB, 100 KB and 1 MB. Typical results on a desktop PC (Windows x64); the limits they must
stay within are in [docs/performance.md](docs/performance.md):

| Benchmark                     | 1 KB    | 100 KB  | 1 MB    |
|-------------------------------|---------|---------|---------|
| Whole frame after a key press | 0.11 ms | 5.5 ms  | 56 ms   |
| Style the note (`layout_job`) | 4.6 us  | 1.3 ms  | 13 ms   |
| Normalize lists               | 0.7 us  | 58 us   | 0.6 ms  |
| Bold the whole note           | 1.8 us  | 0.13 ms | 2.2 ms  |
| Save to disk (with flush)     | 1.0 ms  | 1.1 ms  | 3.6 ms  |
| Load the notes file           | 29 us   | 87 us   | 1.3 ms  |

### Project layout

| File              | Purpose                                                       |
|-------------------|---------------------------------------------------------------|
| `src/main.rs`     | Entry point: lock, load notes, start the GUI, startup errors  |
| `src/lib.rs`      | Library root listing the modules below                        |
| `benches/core.rs` | Criterion benchmarks                                          |
| `benches/support.rs` | Windowless note window shared by benchmarks and budgets    |
| `tests/budgets.rs` | Performance budget tests (release build, `--ignored`)        |
| `scripts/`        | Measure startup, memory, idle CPU and size against budgets    |
| `tests/fixtures/` | A notes file for every format version, to test upgrades        |
| `docs/notes-format.md` | Specification of the notes file format                 |
| `docs/performance.md` | Performance budgets, how to check them, latest figures  |
| `docs/images/`    | Screenshots used in this README                               |
| `docs/release-checklist.md` | Hand tests on real desktops before each release     |
| `packaging/`      | Installer sources and build scripts (MSI, .deb, AppImage)     |
| `build.rs`        | Embeds the icon into the Windows executable                   |
| `src/app.rs`      | Manager window, note windows, autosave                        |
| `src/autostart.rs`| Start with the computer (registry on Windows, XDG on Linux)   |
| `src/backup.rs`   | Daily backups of the notes file and restoring them            |
| `src/editor.rs`   | Editor widget: toolbar commands, shortcuts, live styling      |
| `src/editing.rs`  | Text operations: format toggles, lists, renumbering           |
| `src/error_log.rs`| Error log (`tack.log`) next to the notes file                 |
| `src/export.rs`   | Markdown export                                               |
| `src/import.rs`   | Markdown import (dropped files)                               |
| `src/markup.rs`   | Markup parser and text layout                                 |
| `src/note.rs`     | Note data model                                               |
| `src/saver.rs`    | Background thread that writes the notes file                  |
| `src/storage.rs`  | JSON load/save, data location, single-instance lock           |
| `src/theme.rs`    | Themes and system font loading                                |
| `src/tray.rs`     | System tray icon and menu                                     |
| `src/update.rs`   | Optional daily check for a newer release on GitHub            |

## Performance notes

- Uses the lightweight OpenGL (`glow`) backend instead of `wgpu`, without system font
  discovery. The release binary is about 7.2 MB on Windows and 12.6 MB on Linux, of which
  screen-reader support (AccessKit) is 0.4 MB and 1.5 MB.
- Parsing and styling are a single O(n) pass per frame, and frames only happen on input.
  egui caches the styled text layout, so an unchanged note is never laid out again.
- Most of the memory use is the OpenGL driver, loaded once: about 65 MB with only the list
  window open on Windows. Each open note window adds about 1 MB, so 10 open notes use about
  75 MB in all (measured with the release build). The app's own data is a few megabytes.
- Every release is checked against the budgets in [docs/performance.md](docs/performance.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
