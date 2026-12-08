# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.0-rc.2] - 2026-12-08

### Fixed

- On Windows, the list window no longer stops reacting to clicks and keys while a note is
  pinned (**Pin**, always on top). A note window you leave now lets go of the text cursor, so
  its blinking no longer repaints the pinned window over and over, which kept Windows from
  redrawing the list window.
- List keys typed faster than the screen redraws (two **Enter** presses, or **Enter** then
  **Tab**, arriving together) now act as if typed one at a time. The second Enter used to add
  a plain new line instead of ending the list, and an Enter after typed text could continue the
  list from where the cursor was before the text.

### Known issues

- Screen readers see the list window but not the note windows, so a note's text cannot be
  read aloud yet: eframe 0.37 connects AccessKit to an app's first window only.

## [1.0.0-rc.1] - 2026-12-05

### Added

- `docs/notes-format.md` specifies the notes file format, which is now frozen for 1.x. A
  notes file for every format version (0, 1 and 2) is kept in `tests/fixtures` and must load;
  saving the current one must give back the same file, so the format cannot change by
  accident.
- Property tests (`proptest`, in `tests/text_properties.rs`) feed the markup styling, the
  edit commands and the Markdown conversion random notes, including multi-byte characters.
- **Error log**: failed saves, startup problems, a missing tray and crashes are written to
  `tack.log` next to the notes file, with the time. It never contains note text (a crash is
  logged by its place in the code), repeats of the error on screen are not logged again, and
  it is set aside as `tack.log.old` at 64 KB.
- **Minimize to tray**: minimizing the list window hides it in the tray instead of the
  taskbar; the note windows stay where they are, and **Show notes** brings it back. Not on
  Wayland, which does not report minimized windows.
- **Installers** next to the portable archives in each release: a per-user Windows installer
  (`.msi`, no administrator rights needed), a Debian/Ubuntu package (`.deb`) and an
  `.AppImage`, for x64 and (on Linux) ARM64. Both Linux packages add Tack to the application
  menu with its icon. CI builds them on every push.
- **Start with computer** in an AppImage starts the AppImage file, not the temporary copy of
  the program it runs from.
- **Check for updates** (off by default) in the list window: asks GitHub for the latest
  release at start and once a day, and shows a **Download** link to its page when it is newer.
  It uses the system's `curl` (or `wget`), so Tack carries no HTTPS library, and it never
  downloads or installs anything.
- **Settings** view of the list window (a button next to Trash): the version and project page,
  the notes folder with an **Open** button and whether portable mode is on, where the log is,
  **Start with computer**, **Check for updates**, and every keyboard shortcut. The two
  checkboxes and the zoom hint moved there from the bottom of the list window.
- **Keyboard use of the list window**: Down from the search box enters the list, Enter opens
  the focused note, Delete moves it to the trash and focuses the next one, Escape leaves Trash
  or Settings, and the list scrolls to the note the keyboard reaches. A test opens every view,
  drop-down and menu and checks that each control has an accessible name.
- **Screen readers** (Narrator, NVDA, Orca) can now read and operate the list window: the
  release build includes egui's AccessKit support, which the GUI tests had checked but the app
  had left out. It adds 0.4 MB to the Windows binary and 1.5 MB to the Linux one.
- Two dark note colors for dark themes, **Charcoal** and **Midnight**, with light toolbar text.
  Every note color's toolbar text now meets the WCAG AA contrast level (tested).
- **Performance budgets** in `docs/performance.md`, checked before each release: typing
  latency on notes up to 1 MB, loading and saving (`tests/budgets.rs`, run with
  `--release -- --ignored`), and startup time, memory per note window, idle CPU and program
  size (`scripts/measure-app.ps1` and `scripts/measure-app.sh`, which run a throwaway
  portable copy). New benchmarks time a whole key-press frame and loading the notes file.
- A user guide with screenshots in the README, and `docs/release-checklist.md`: the hand
  tests on Windows 10 and 11, Ubuntu GNOME (X11 and Wayland), KDE Plasma, Xfce and
  Raspberry Pi OS that each release must pass. A tag with a suffix (`v1.0.0-rc.1`) is now
  published as a pre-release, which the update check does not offer.
- The notes file format is now version 3 (see `docs/notes-format.md`), for the update setting
  and the new colors; older Tack versions refuse a version 3 file instead of losing them.

### Changed

- A crash no longer loses what was typed in the last half second: release builds now unwind
  on a panic instead of aborting, and the unsaved notes are written before Tack exits. The
  release binary grows from about 5.5 MB to 6.6 MB.

### Fixed

- **Ctrl+B**, a word, then **Ctrl+B** again now ends the bold (and the same for the other
  styles): the second press steps past the closing marker. It used to insert another empty
  pair, leaving stray `****` that moved along with the cursor.
- Starting a second copy of Tack (a portable one, or a newer download) pointed the
  **Start with computer** entry at itself, so the copy you set up stopped starting at sign-in.
  Now only a copy whose entry names a program that is gone takes the entry over.
- Bold (or another style) applied twice to a selection across several lines added the markers
  again instead of removing them. Selecting `**wo` of a bold word and pressing Ctrl+B now
  removes the bold, and pressing a style shortcut twice with nothing selected takes the
  inserted markers back out.
- Markdown import no longer drops a note's final newline or a backslash that really ends a
  line (such as `C:\dir\`), and reads tab-indented list items as lists.

### Known issues

- On Windows, while any note is pinned (**Pin**, always on top), the list window ignores
  clicks and keys until the note is unpinned: Windows stops sending it redraw events, so its
  contents never update. Note windows are not affected. To be fixed in the next release
  candidate.
- Screen readers see the list window but not the note windows, so a note's text cannot be
  read aloud yet: eframe 0.37 connects AccessKit to an app's first window only.

## [0.3.0] - 2026-12-04

### Added

- **Start with computer** checkbox in the list window: Tack starts hidden in the tray when
  you sign in (Windows `Run` registry key, Linux XDG autostart). An existing entry is updated
  if the app has moved. `tack --hidden` starts with every window hidden when there is a tray.
- **Sorting** in the list window by last edited (default), title, color or creation order,
  and a **Star** button that keeps a note at the top. Hovering a note shows when it was last
  edited.
- **Trash with undo**: Delete moves a note to the trash in one click, with an Undo link.
  The Trash view restores notes or deletes them for good (Delete then Confirm, or Empty
  trash); notes are deleted for good 30 days after they were trashed. Export skips the trash.
- **Daily backups**: before the first save of each day the notes file is copied to
  `backups/notes-YYYY-MM-DD.json`, keeping the newest 7. The Trash view restores one after a
  confirming click, first saving the current notes as `backups/notes-before-restore.json`.
- **Markdown import**: drop `.md`, `.markdown` or `.txt` files on any window to add each as
  a note. Export then import gives back the same notes; Markdown `__bold__` becomes bold.

### Changed

- Notes file format version 2 adds the last-edited time, the star, the trash time and the
  sort order. Version 1 files are upgraded on load; Tack 0.2 refuses version 2 files instead
  of dropping the new fields. A version 1 file is kept in `tests/fixtures` to test the upgrade.
- Closing the list window now hides every window and keeps Tack running in the tray. Quit
  from the tray menu to exit. Without a tray icon, closing still quits.
- On Linux, notes use the desktop's sans-serif font from fontconfig (`fc-match`) when it has
  a bold face. Without fontconfig, DejaVu, Noto and Liberation Sans are also found in the user
  font folders and `/usr/local/share/fonts`, not only at fixed paths under `/usr/share/fonts`.
  Each face's weight is checked, and a font egui cannot read is skipped instead of stopping
  the app.
- The README's memory figures are corrected: an open note window costs about 1 MB, not 30 MB.

## [0.2.0] - 2026-12-04

### Added

- Continuous integration on Windows x64, Linux x64 and Linux ARM64: formatting, clippy, tests,
  doctests and rustdoc, all with warnings denied.
- GUI tests with `egui_kittest` for the manager window (new note, Ctrl+N, delete confirmation,
  reopening, theme picker, Ctrl+scroll zoom) and the note window (toolbar, pin, color, typing).
- `criterion` benchmarks (`cargo bench`) for layout, list normalization, formatting toggles and
  saving, on 1 KB, 100 KB and 1 MB notes.
- **Search** box in the manager window: filters the list to notes containing the text, ignoring
  case.
- **Checklists**: `[ ] item` lines with a clickable box (toolbar button or Ctrl+Shift+C). Typing
  `- [ ] ` also starts one, Enter continues the list, and checked items are struck through.
- **Clickable links**: `http://` and `https://` addresses are underlined in the accent color.
  Ctrl+click opens them in the default browser; a plain click still edits the text.
- **Markdown export**: the Export button saves every note as a `.md` file in a new
  `Tack export` folder in Documents, never overwriting an earlier export.
- **Tray icon** with New note, Show notes, Hide notes and Quit; clicking the icon shows the
  notes. On Linux it uses the StatusNotifierItem D-Bus protocol, so no GTK is needed.
- Screen-reader names for the theme picker and the note editor.
- Release workflow: pushing a `v*` tag publishes Windows x64, Linux x64 and Linux ARM64
  archives with checksums and the changelog section as release notes.

### Changed

- The code is now a library plus a thin executable, so benchmarks and doc examples can use it.
- Autosave writes and flushes the notes file on a background thread instead of the UI thread.
  If several saves queue up behind a slow disk, only the newest is written. Closing the app
  still waits for the last save.

### Fixed

- Formatting and list commands on large selections took time quadratic in the note size (641 ms
  to bold a 1 MB note). Edits are now applied in one pass: 2.2 ms for the same note.

## [0.1.1] - 2026-11-25

### Changed

- Renamed the app from Sticky Notes to **Tack**. The executable is now `tack` (`tack.exe`).
- Notes now live in `%APPDATA%\tack` (Windows) or `~/.local/share/tack` (Linux), and the
  portable folder is `tack_data`. Existing `sticky_notes` and `sticky_notes_data` folders are
  moved to the new names automatically on first start.
- Errors that would previously have started the app with an empty note list (an unreadable
  notes file) now stop startup with a message, so autosave can never overwrite existing notes.
- The manager window is at least 300 points wide so its toolbar never overlaps.
- Licensed under MIT OR Apache-2.0 (previously MIT only).

### Added

- App icon, embedded in the Windows executable and shown on every window.
- Single-instance lock: a second copy shows "Tack is already running" and exits instead of
  overwriting the first copy's notes.
- **Gather** button in the manager window that moves every open note next to it, for notes
  left off-screen after a monitor change.
- Format `version` field in `notes.json`. Files written by a newer, incompatible version are
  refused instead of being silently downgraded.

### Fixed

- Saves are flushed to disk (`fsync`) before replacing the notes file, so a power loss can no
  longer leave an empty or truncated file.

## [0.1.0] - 2026-11-22

### Added

- First version: one native window per note, Markdown-like rich text (bold, italic, underline,
  strikethrough, inline code, headings, bulleted and numbered lists), autosave with atomic
  writes, portable mode, Dark / Light / Dark blue / Gray themes, and Ctrl+scroll zoom.

[Unreleased]: https://github.com/BrandonG2001/tack/compare/v1.0.0-rc.2...HEAD
[1.0.0-rc.2]: https://github.com/BrandonG2001/tack/compare/v1.0.0-rc.1...v1.0.0-rc.2
[1.0.0-rc.1]: https://github.com/BrandonG2001/tack/compare/v0.3.0...v1.0.0-rc.1
[0.3.0]: https://github.com/BrandonG2001/tack/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/BrandonG2001/tack/releases/tag/v0.2.0
