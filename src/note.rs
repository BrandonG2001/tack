//! The persisted note data model.

use std::borrow::Cow;

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

use crate::markup::line_prefix_len;
use crate::theme::AppTheme;

/// Title shown for notes without any text.
const UNTITLED: &str = "Untitled note";

/// Maximum number of characters kept in a note title.
const MAX_TITLE_CHARS: usize = 48;

/// Stable identifier of a note.
///
/// A newtype so a note id can never be confused with another integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NoteId(u64);

impl NoteId {
    /// The raw numeric value, used to derive stable window ids.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Accent color of a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NoteColor {
    /// Classic sticky-note yellow.
    #[default]
    Yellow,
    /// Mint green.
    Green,
    /// Soft pink.
    Pink,
    /// Lavender.
    Purple,
    /// Sky blue.
    Blue,
    /// Neutral gray.
    Gray,
}

impl NoteColor {
    /// Every color, in menu order.
    pub const ALL: [Self; 6] = [
        Self::Yellow,
        Self::Green,
        Self::Pink,
        Self::Purple,
        Self::Blue,
        Self::Gray,
    ];

    /// Light pastel accent; always paired with dark text for contrast.
    #[must_use]
    pub const fn accent(self) -> Color32 {
        match self {
            Self::Yellow => Color32::from_rgb(0xF7, 0xD7, 0x74),
            Self::Green => Color32::from_rgb(0xA8, 0xE6, 0xA1),
            Self::Pink => Color32::from_rgb(0xF4, 0xA7, 0xC0),
            Self::Purple => Color32::from_rgb(0xC9, 0xB2, 0xF0),
            Self::Blue => Color32::from_rgb(0x9C, 0xCB, 0xF5),
            Self::Gray => Color32::from_rgb(0xC8, 0xC8, 0xC8),
        }
    }

    /// Human readable name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Pink => "Pink",
            Self::Purple => "Purple",
            Self::Blue => "Blue",
            Self::Gray => "Gray",
        }
    }
}

/// Saved window placement in egui points: outer position and inner size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowRect {
    /// Left edge of the window frame.
    pub x: f32,
    /// Top edge of the window frame.
    pub y: f32,
    /// Width of the content area.
    pub width: f32,
    /// Height of the content area.
    pub height: f32,
}

/// A single sticky note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Unique identifier.
    pub id: NoteId,
    /// Note content in the markup described in [`crate::markup`].
    #[serde(default)]
    pub text: String,
    /// Accent color.
    #[serde(default)]
    pub color: NoteColor,
    /// Whether the note window is open.
    #[serde(default)]
    pub open: bool,
    /// Whether the note window stays above other windows.
    #[serde(default)]
    pub always_on_top: bool,
    /// Last known window placement.
    #[serde(default)]
    pub rect: Option<WindowRect>,
}

impl Note {
    /// The note's title: its first non-blank line without markup.
    ///
    /// # Returns
    ///
    /// A borrowed slice of the text when no markup must be stripped, an owned string otherwise.
    #[must_use]
    pub fn title(&self) -> Cow<'_, str> {
        let Some(line) = self.text.lines().find(|line| !line.trim().is_empty()) else {
            return Cow::Borrowed(UNTITLED);
        };
        let line = line[line_prefix_len(line)..].trim();
        let line = line
            .char_indices()
            .nth(MAX_TITLE_CHARS)
            .map_or(line, |(index, _)| &line[..index]);
        let is_markup = |c: char| matches!(c, '*' | '_' | '~' | '`');
        if line.contains(is_markup) {
            let stripped: String = line.chars().filter(|&c| !is_markup(c)).collect();
            if stripped.trim().is_empty() {
                Cow::Borrowed(UNTITLED)
            } else {
                Cow::Owned(stripped)
            }
        } else if line.is_empty() {
            Cow::Borrowed(UNTITLED)
        } else {
            Cow::Borrowed(line)
        }
    }

    /// Whether the note's text contains `query`, ignoring case.
    ///
    /// The title is the first line of the text, so searching the text covers it.
    ///
    /// # Arguments
    ///
    /// * `query` - Search text, already lowercased; empty matches every note
    ///
    /// # Examples
    ///
    /// ```
    /// # use tack::note::NoteStore;
    /// let mut store = NoteStore::default();
    /// let id = store.create_note();
    /// let note = store.get_mut(id).expect("just created");
    /// note.text.push_str("Buy MILK");
    /// assert!(note.matches("milk"));
    /// assert!(!note.matches("eggs"));
    /// ```
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        contains_lowercase(&self.text, query)
    }
}

/// Whether `haystack` contains `needle` when `haystack` is lowercased.
///
/// Lowercases character by character while comparing instead of building a lowercased copy of
/// the haystack, so searching many notes allocates nothing. Runs in O(haystack x needle), and
/// needles are short search terms.
fn contains_lowercase(haystack: &str, needle: &str) -> bool {
    needle.is_empty()
        || haystack.char_indices().any(|(start, _)| {
            // `flat_map` because one character can lowercase to several (e.g. Turkish dotted I).
            let mut lowered = haystack[start..].chars().flat_map(char::to_lowercase);
            needle.chars().all(|wanted| lowered.next() == Some(wanted))
        })
}

/// Version of the notes file format written by this build.
///
/// Bump it whenever the format changes in a way older builds cannot read, and convert older
/// files in [`NoteStore::upgrade_format`].
pub const FORMAT_VERSION: u32 = 1;

/// Everything that is persisted to disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteStore {
    /// Format version; files from before versioning have none and read as 0.
    #[serde(default)]
    version: u32,
    /// Selected UI theme.
    #[serde(default)]
    pub theme: AppTheme,
    /// UI zoom factor.
    #[serde(default = "default_zoom")]
    pub zoom: f32,
    /// Next id to hand out.
    #[serde(default)]
    next_id: u64,
    /// All notes, in creation order.
    #[serde(default)]
    pub notes: Vec<Note>,
}

/// Serde default for [`NoteStore::zoom`].
const fn default_zoom() -> f32 {
    1.0
}

impl Default for NoteStore {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            theme: AppTheme::default(),
            zoom: default_zoom(),
            next_id: 0,
            notes: Vec::new(),
        }
    }
}

impl NoteStore {
    /// Bring a store just read from disk up to [`FORMAT_VERSION`].
    ///
    /// Version 0 (files from before versioning) has the same layout as version 1, so only the
    /// version number changes.
    ///
    /// # Errors
    ///
    /// Returns the version found if it is newer than this build understands. Saving such a
    /// store would silently drop the newer fields, so it must not be used.
    pub const fn upgrade_format(&mut self) -> Result<(), u32> {
        if self.version > FORMAT_VERSION {
            return Err(self.version);
        }
        self.version = FORMAT_VERSION;
        Ok(())
    }

    /// Create a new, open, empty note.
    ///
    /// # Returns
    ///
    /// The id of the new note.
    pub fn create_note(&mut self) -> NoteId {
        // Guard against hand-edited files whose `next_id` lags behind existing ids.
        let max_existing = self
            .notes
            .iter()
            .map(|note| note.id.0 + 1)
            .max()
            .unwrap_or(0);
        let id = NoteId(self.next_id.max(max_existing));
        self.next_id = id.0 + 1;
        self.notes.push(Note {
            id,
            text: String::new(),
            color: NoteColor::default(),
            open: true,
            always_on_top: false,
            rect: None,
        });
        id
    }

    /// Find a note by id.
    #[must_use]
    pub fn get(&self, id: NoteId) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    /// Find a note by id for modification.
    pub fn get_mut(&mut self, id: NoteId) -> Option<&mut Note> {
        self.notes.iter_mut().find(|note| note.id == id)
    }

    /// Delete a note.
    ///
    /// # Returns
    ///
    /// `true` if the note existed.
    pub fn remove(&mut self, id: NoteId) -> bool {
        let before = self.notes.len();
        self.notes.retain(|note| note.id != id);
        self.notes.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note_with(text: &str) -> Note {
        let mut store = NoteStore::default();
        let id = store.create_note();
        let mut note = store.get(id).expect("note was just created").clone();
        note.text = text.to_owned();
        note
    }

    #[test]
    fn title_uses_first_non_blank_line() {
        assert_eq!(note_with("\n  \nShopping\nmilk").title(), "Shopping");
    }

    #[test]
    fn title_strips_markup_and_prefixes() {
        assert_eq!(note_with("# **Big** idea").title(), "Big idea");
        assert_eq!(note_with("1. first").title(), "first");
    }

    #[test]
    fn title_borrows_when_no_markup() {
        assert!(matches!(note_with("plain").title(), Cow::Borrowed("plain")));
    }

    #[test]
    fn title_falls_back_for_empty_notes() {
        assert_eq!(note_with("").title(), UNTITLED);
        assert_eq!(note_with("****").title(), UNTITLED);
    }

    #[test]
    fn title_is_truncated_on_char_boundary() {
        let long = "\u{e9}".repeat(100);
        assert_eq!(note_with(&long).title().chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn search_ignores_case_and_finds_any_line() {
        let note = note_with("Shopping\nBuy **Milk** at the Caf\u{c9}");
        assert!(note.matches(""));
        assert!(note.matches("shop"));
        assert!(note.matches("milk"));
        assert!(note.matches("caf\u{e9}"));
        assert!(!note.matches("bread"));
    }

    #[test]
    fn search_handles_needle_longer_than_text() {
        assert!(!note_with("ab").matches("abc"));
    }

    #[test]
    fn create_get_remove() {
        let mut store = NoteStore::default();
        let first = store.create_note();
        let second = store.create_note();
        assert_ne!(first, second);
        assert!(store.get(first).is_some_and(|note| note.open));
        store.get_mut(first).expect("exists").text.push('x');
        assert_eq!(store.get(first).map(|note| note.text.as_str()), Some("x"));
        assert!(store.remove(first));
        assert!(!store.remove(first));
        assert_eq!(store.notes.len(), 1);
    }

    #[test]
    fn create_note_skips_existing_ids() {
        let mut store = NoteStore::default();
        store.create_note();
        store.next_id = 0;
        let id = store.create_note();
        assert_eq!(id.get(), 1);
    }

    #[test]
    fn upgrade_format_stamps_old_and_refuses_newer() {
        let mut store = NoteStore {
            version: 0,
            ..NoteStore::default()
        };
        assert_eq!(store.upgrade_format(), Ok(()));
        assert_eq!(store.version, FORMAT_VERSION);

        store.version = FORMAT_VERSION + 1;
        assert_eq!(store.upgrade_format(), Err(FORMAT_VERSION + 1));
    }

    #[test]
    fn accents_are_distinct() {
        for (index, color) in NoteColor::ALL.iter().enumerate() {
            assert!(
                NoteColor::ALL[index + 1..]
                    .iter()
                    .all(|other| other.accent() != color.accent())
            );
        }
    }
}
