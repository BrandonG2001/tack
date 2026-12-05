# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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

[Unreleased]: https://github.com/BrandonG2001/tack/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/BrandonG2001/tack/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/BrandonG2001/tack/releases/tag/v0.1.0
