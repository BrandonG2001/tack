//! Tack: a minimal, fast, memory-efficient sticky notes app with rich-text formatting.
//!
//! The executable (`src/main.rs`) is a thin wrapper around this library. Keeping the logic in a
//! library lets benchmarks in `benches/` and doc-tests call it directly.

pub mod app;
pub mod autostart;
pub mod backup;
pub mod editing;
pub mod editor;
pub mod error_log;
pub mod export;
pub mod import;
pub mod markup;
pub mod note;
pub mod saver;
pub mod storage;
pub mod theme;
pub mod tray;
pub mod update;
