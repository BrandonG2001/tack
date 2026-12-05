//! The persisted note data model.

use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

use crate::markup::line_prefix_len;
use crate::theme::AppTheme;

/// Title shown for notes without any text.
const UNTITLED: &str = "Untitled note";

/// Days a note stays in the trash before it is deleted for good.
pub const TRASH_DAYS: u64 = 30;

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

/// A moment in time, in whole seconds since 1970-01-01 UTC (the Unix epoch).
///
/// Stored as a plain number in the notes file. Ordering compares moments, so a later time is
/// greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(u64);

impl Timestamp {
    /// The current time; a clock set before 1970 reads as the epoch itself.
    #[must_use]
    pub fn now() -> Self {
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH);
        Self(since_epoch.map_or(0, |elapsed| elapsed.as_secs()))
    }

    /// A timestamp `seconds` after the epoch.
    #[must_use]
    pub const fn from_secs(seconds: u64) -> Self {
        Self(seconds)
    }

    /// Seconds since the epoch.
    #[must_use]
    pub const fn secs(self) -> u64 {
        self.0
    }

    /// The day of this moment as `YYYY-MM-DD`, in UTC.
    ///
    /// # Examples
    ///
    /// ```
    /// use tack::note::Timestamp;
    ///
    /// assert_eq!(Timestamp::from_secs(0).utc_date(), "1970-01-01");
    /// assert_eq!(Timestamp::from_secs(951_782_400).utc_date(), "2000-02-29");
    /// ```
    #[must_use]
    pub fn utc_date(self) -> String {
        let (year, month, day) = civil_from_days(self.0 / SECONDS_PER_DAY);
        format!("{year:04}-{month:02}-{day:02}")
    }

    /// This moment as `YYYY-MM-DD HH:MM:SS UTC`.
    ///
    /// # Examples
    ///
    /// ```
    /// use tack::note::Timestamp;
    ///
    /// let time = Timestamp::from_secs(1_798_761_599);
    /// assert_eq!(time.utc_date_time(), "2026-12-31 23:59:59 UTC");
    /// ```
    #[must_use]
    pub fn utc_date_time(self) -> String {
        let seconds = self.0 % SECONDS_PER_DAY;
        let (hour, minute, second) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
        format!("{} {hour:02}:{minute:02}:{second:02} UTC", self.utc_date())
    }

    /// How long before `now` this moment was, in words.
    ///
    /// # Examples
    ///
    /// ```
    /// use tack::note::Timestamp;
    ///
    /// let now = Timestamp::from_secs(10_000);
    /// assert_eq!(Timestamp::from_secs(9_990).ago(now), "just now");
    /// assert_eq!(Timestamp::from_secs(9_880).ago(now), "2 minutes ago");
    /// assert_eq!(Timestamp::from_secs(6_400).ago(now), "1 hour ago");
    /// ```
    #[must_use]
    pub fn ago(self, now: Self) -> String {
        const MINUTE: u64 = 60;
        const HOUR: u64 = 60 * MINUTE;
        const DAY: u64 = 24 * HOUR;
        // `saturating_sub` stops at 0 instead of overflowing when the clock went backwards.
        let elapsed = now.0.saturating_sub(self.0);
        let (count, unit) = match elapsed {
            0..MINUTE => return String::from("just now"),
            MINUTE..HOUR => (elapsed / MINUTE, "minute"),
            HOUR..DAY => (elapsed / HOUR, "hour"),
            DAY.. => (elapsed / DAY, "day"),
        };
        let plural = if count == 1 { "" } else { "s" };
        format!("{count} {unit}{plural} ago")
    }
}

/// Seconds in a day; Unix time has no leap seconds, so every day has exactly this many.
pub(crate) const SECONDS_PER_DAY: u64 = 86_400;

/// Year, month and day of the date `days` after 1970-01-01, in the proleptic Gregorian
/// calendar. This is Howard Hinnant's well-known `civil_from_days` algorithm, specialized to
/// dates after 1970 so unsigned arithmetic suffices.
const fn civil_from_days(days: u64) -> (u64, u64, u64) {
    // Shift the epoch to 0000-03-01, so leap days fall at the end of each "year".
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

/// Accent color of a note.
///
/// `PartialOrd`/`Ord` order the colors as declared (the menu order), for sorting by color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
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
    /// Near-black gray, for dark themes (light text on the toolbar).
    Charcoal,
    /// Deep navy blue, for dark themes (light text on the toolbar).
    Midnight,
}

impl NoteColor {
    /// Every color, in menu order.
    pub const ALL: [Self; 8] = [
        Self::Yellow,
        Self::Green,
        Self::Pink,
        Self::Purple,
        Self::Blue,
        Self::Gray,
        Self::Charcoal,
        Self::Midnight,
    ];

    /// Toolbar color: a light pastel, or for [`Self::is_dark`] colors a deep shade.
    #[must_use]
    pub const fn accent(self) -> Color32 {
        match self {
            Self::Yellow => Color32::from_rgb(0xF7, 0xD7, 0x74),
            Self::Green => Color32::from_rgb(0xA8, 0xE6, 0xA1),
            Self::Pink => Color32::from_rgb(0xF4, 0xA7, 0xC0),
            Self::Purple => Color32::from_rgb(0xC9, 0xB2, 0xF0),
            Self::Blue => Color32::from_rgb(0x9C, 0xCB, 0xF5),
            Self::Gray => Color32::from_rgb(0xC8, 0xC8, 0xC8),
            Self::Charcoal => Color32::from_rgb(0x3A, 0x3D, 0x42),
            Self::Midnight => Color32::from_rgb(0x24, 0x33, 0x55),
        }
    }

    /// Whether the accent is dark, so text and highlights on it must be light.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        match self {
            Self::Yellow | Self::Green | Self::Pink | Self::Purple | Self::Blue | Self::Gray => {
                false
            }
            Self::Charcoal | Self::Midnight => true,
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
            Self::Charcoal => "Charcoal",
            Self::Midnight => "Midnight",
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
    /// When the text last changed; `None` for notes from before format version 2.
    #[serde(default)]
    pub modified: Option<Timestamp>,
    /// Whether the note is listed above the others in the list window.
    #[serde(default)]
    pub starred: bool,
    /// When the note was moved to the trash; `None` if it is not in the trash.
    #[serde(default)]
    pub trashed: Option<Timestamp>,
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

/// Compare two strings ignoring case, without allocating lowercased copies.
fn cmp_ignoring_case(left: &str, right: &str) -> Ordering {
    // Iterators compare element by element, like Python's comparison of two sequences.
    // Plain ASCII (most titles) is compared byte by byte, several times faster than the
    // Unicode-aware path below; `is_ascii` itself is a fast vectorized scan.
    if left.is_ascii() && right.is_ascii() {
        return left
            .bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()));
    }
    left.chars()
        .flat_map(char::to_lowercase)
        .cmp(right.chars().flat_map(char::to_lowercase))
}

/// Order of the notes in the list window (after starred notes, which always come first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NoteSort {
    /// Most recently edited first; notes never edited since format version 2 come last.
    #[default]
    LastEdited,
    /// Alphabetically by title, ignoring case.
    Title,
    /// By color, in the color menu's order.
    Color,
    /// Oldest first, as the notes were created.
    Created,
}

impl NoteSort {
    /// Every order, in menu order.
    pub const ALL: [Self; 4] = [Self::LastEdited, Self::Title, Self::Color, Self::Created];

    /// Human readable name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::LastEdited => "Last edited",
            Self::Title => "Title",
            Self::Color => "Color",
            Self::Created => "Created",
        }
    }

    /// Compare two listed notes in this order.
    fn compare(self, left: &ListedNote<'_>, right: &ListedNote<'_>) -> Ordering {
        match self {
            // Reversed (`right` first) for newest first; `None` sorts below every time.
            Self::LastEdited => right.note.modified.cmp(&left.note.modified),
            Self::Title => cmp_ignoring_case(&left.title, &right.title),
            Self::Color => left.note.color.cmp(&right.note.color),
            // The store keeps notes in creation order, and the sort keeps ties in place.
            Self::Created => Ordering::Equal,
        }
    }
}

/// A note as shown in the list window, with its title worked out once.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedNote<'a> {
    /// The note.
    pub note: &'a Note,
    /// Its title, from [`Note::title`].
    pub title: Cow<'a, str>,
}

/// Version of the notes file format written by this build.
///
/// The format is specified in `docs/notes-format.md`. Raise this for any change to the fields,
/// even an added one (an older build would drop it when saving), convert older files in
/// [`NoteStore::upgrade_format`], and add a `tests/fixtures/notes_v<N>.json` for the new
/// version. Version 2 added `modified`, `starred`, `trashed` and `sort`; version 3 added
/// `check_updates`.
pub const FORMAT_VERSION: u32 = 3;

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
    /// Order of the list window.
    #[serde(default)]
    pub sort: NoteSort,
    /// Whether to look for a newer release on GitHub (off unless the user turns it on).
    #[serde(default)]
    pub check_updates: bool,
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
            sort: NoteSort::default(),
            check_updates: false,
            next_id: 0,
            notes: Vec::new(),
        }
    }
}

impl NoteStore {
    /// Bring a store just read from disk up to [`FORMAT_VERSION`].
    ///
    /// Versions 0 (files from before versioning) to 2 need no conversion: version 1 only
    /// added the version number, the fields added by version 2 default to "never edited",
    /// "not starred", "not in the trash" and "last edited" order, and the one added by
    /// version 3 to "no update check". So only the version number changes.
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
            // A new note counts as just edited, so it shows at the top of the list.
            modified: Some(Timestamp::now()),
            starred: false,
            trashed: None,
        });
        id
    }

    /// The notes matching `query`, starred ones first, then in [`Self::sort`] order.
    ///
    /// # Arguments
    ///
    /// * `query` - Search text, already lowercased; empty lists every note
    ///
    /// # Examples
    ///
    /// ```
    /// use tack::note::{NoteSort, NoteStore};
    ///
    /// let mut store = NoteStore::default();
    /// for text in ["banana", "Apple", "cherry"] {
    ///     let id = store.create_note();
    ///     store.get_mut(id).expect("just created").text = text.to_owned();
    /// }
    /// store.notes[2].starred = true;
    /// store.sort = NoteSort::Title;
    /// let titles: Vec<_> = store.listed("").into_iter().map(|listed| listed.title).collect();
    /// assert_eq!(titles, ["cherry", "Apple", "banana"]);
    /// ```
    #[must_use]
    pub fn listed(&self, query: &str) -> Vec<ListedNote<'_>> {
        let mut listed = self.listed_where(|note| note.trashed.is_none() && note.matches(query));
        // `sort_by` is stable (ties keep creation order). `true > false`, so comparing
        // `right` to `left` puts starred notes first.
        listed.sort_by(|left, right| {
            right
                .note
                .starred
                .cmp(&left.note.starred)
                .then_with(|| self.sort.compare(left, right))
        });
        listed
    }

    /// The notes in the trash, most recently trashed first.
    #[must_use]
    pub fn trashed(&self) -> Vec<ListedNote<'_>> {
        let mut trashed = self.listed_where(|note| note.trashed.is_some());
        // `Reverse` flips the order (like `reverse=True` in Python), for newest first.
        trashed.sort_by_key(|entry| Reverse(entry.note.trashed));
        trashed
    }

    /// The notes for which `keep` holds, in creation order, with their titles.
    fn listed_where(&self, keep: impl Fn(&Note) -> bool) -> Vec<ListedNote<'_>> {
        self.notes
            .iter()
            .filter(|note| keep(note))
            .map(|note| ListedNote {
                note,
                title: note.title(),
            })
            .collect()
    }

    /// How many notes are in the trash.
    #[must_use]
    pub fn trash_len(&self) -> usize {
        self.notes
            .iter()
            .filter(|note| note.trashed.is_some())
            .count()
    }

    /// The notes not in the trash, in creation order.
    pub fn active(&self) -> impl Iterator<Item = &Note> {
        self.notes.iter().filter(|note| note.trashed.is_none())
    }

    /// Move a note to the trash, closing its window.
    ///
    /// # Arguments
    ///
    /// * `id` - The note to trash
    /// * `now` - The current time, from which the note is kept for [`TRASH_DAYS`]
    ///
    /// # Returns
    ///
    /// Whether the note's window was open, so that undoing can reopen it; `None` if there is
    /// no such note.
    pub fn trash(&mut self, id: NoteId, now: Timestamp) -> Option<bool> {
        let note = self.get_mut(id)?;
        note.trashed = Some(now);
        Some(std::mem::replace(&mut note.open, false))
    }

    /// Take a note back out of the trash.
    ///
    /// # Arguments
    ///
    /// * `id` - The note to restore
    /// * `open` - Whether to open its window
    ///
    /// # Returns
    ///
    /// `true` if the note existed.
    pub fn restore(&mut self, id: NoteId, open: bool) -> bool {
        let Some(note) = self.get_mut(id) else {
            return false;
        };
        note.trashed = None;
        note.open = open;
        true
    }

    /// Delete every note in the trash for good.
    ///
    /// # Returns
    ///
    /// How many notes were deleted.
    pub fn empty_trash(&mut self) -> usize {
        self.remove_where(|note| note.trashed.is_some())
    }

    /// Delete for good the notes that have been in the trash for [`TRASH_DAYS`] or more.
    ///
    /// # Arguments
    ///
    /// * `now` - The current time
    ///
    /// # Returns
    ///
    /// How many notes were deleted.
    ///
    /// # Examples
    ///
    /// ```
    /// use tack::note::{NoteStore, TRASH_DAYS, Timestamp};
    ///
    /// let day = 24 * 60 * 60;
    /// let mut store = NoteStore::default();
    /// let id = store.create_note();
    /// store.trash(id, Timestamp::from_secs(0));
    /// assert_eq!(store.purge_trash(Timestamp::from_secs((TRASH_DAYS - 1) * day)), 0);
    /// assert_eq!(store.purge_trash(Timestamp::from_secs(TRASH_DAYS * day)), 1);
    /// ```
    pub fn purge_trash(&mut self, now: Timestamp) -> usize {
        const KEEP_SECONDS: u64 = TRASH_DAYS * 24 * 60 * 60;
        // Time in the trash, which is 0 if the clock moved back: such notes are kept.
        self.remove_where(|note| {
            note.trashed
                .is_some_and(|trashed| now.0.saturating_sub(trashed.0) >= KEEP_SECONDS)
        })
    }

    /// Delete every note for which `doomed` holds, returning how many there were.
    fn remove_where(&mut self, doomed: impl Fn(&Note) -> bool) -> usize {
        let before = self.notes.len();
        // `retain` keeps the notes for which the closure returns `true`, in one pass.
        self.notes.retain(|note| !doomed(note));
        before - self.notes.len()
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
        self.remove_where(|note| note.id == id) > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_follow_the_calendar() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        let date = |seconds| Timestamp::from_secs(seconds).utc_date();
        assert_eq!(date(1_700_000_000), "2023-11-14");
        assert_eq!(date(951_868_800), "2000-03-01");
        assert_eq!(date(1_798_761_599), "2026-12-31");
        let midnight = Timestamp::from_secs(1_798_761_600);
        assert_eq!(midnight.utc_date_time(), "2027-01-01 00:00:00 UTC");
    }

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

    /// A store with one note per `(text, color, modified)`, in that creation order.
    fn store_of(notes: &[(&str, NoteColor, Option<u64>)]) -> NoteStore {
        let mut store = NoteStore::default();
        for &(text, color, modified) in notes {
            let id = store.create_note();
            let note = store.get_mut(id).expect("just created");
            note.text = text.to_owned();
            note.color = color;
            note.modified = modified.map(Timestamp::from_secs);
        }
        store
    }

    fn listed_texts(store: &NoteStore, query: &str) -> Vec<String> {
        store
            .listed(query)
            .iter()
            .map(|entry| entry.note.text.clone())
            .collect()
    }

    #[test]
    fn notes_are_listed_in_each_sort_order() {
        let mut store = store_of(&[
            ("old", NoteColor::Blue, Some(10)),
            ("never", NoteColor::Yellow, None),
            ("new", NoteColor::Green, Some(30)),
        ]);
        let expected = [
            (NoteSort::LastEdited, ["new", "old", "never"]),
            (NoteSort::Title, ["never", "new", "old"]),
            (NoteSort::Color, ["never", "new", "old"]),
            (NoteSort::Created, ["old", "never", "new"]),
        ];
        for (sort, order) in expected {
            store.sort = sort;
            assert_eq!(listed_texts(&store, ""), order, "{sort:?}");
        }
    }

    #[test]
    fn starred_notes_come_first_and_search_filters() {
        let mut store = store_of(&[
            ("apple pie", NoteColor::Yellow, Some(30)),
            ("banana", NoteColor::Yellow, Some(20)),
            ("apple tart", NoteColor::Yellow, Some(10)),
        ]);
        store.notes[2].starred = true;
        assert_eq!(
            listed_texts(&store, ""),
            ["apple tart", "apple pie", "banana"]
        );
        assert_eq!(listed_texts(&store, "apple"), ["apple tart", "apple pie"]);
    }

    #[test]
    fn titles_compare_ignoring_case() {
        assert_eq!(cmp_ignoring_case("apple", "Banana"), Ordering::Less);
        assert_eq!(cmp_ignoring_case("ÉCOLE", "école"), Ordering::Equal);
        assert_eq!(cmp_ignoring_case("ab", "a"), Ordering::Greater);
    }

    #[test]
    fn ago_counts_whole_units_and_pluralizes() {
        let now = Timestamp::from_secs(1_000_000);
        let ago = |seconds: u64| Timestamp::from_secs(1_000_000 - seconds).ago(now);
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(3 * 3600 + 59), "3 hours ago");
        assert_eq!(ago(86_400), "1 day ago");
        assert_eq!(ago(10 * 86_400), "10 days ago");
        // A time after `now` (clock changed) reads as just now.
        assert_eq!(Timestamp::from_secs(1_000_100).ago(now), "just now");
    }

    #[test]
    fn trashed_notes_leave_the_list_and_come_back() {
        let mut store = store_of(&[
            ("a", NoteColor::Yellow, Some(1)),
            ("b", NoteColor::Yellow, Some(2)),
        ]);
        let [first, second] = [store.notes[0].id, store.notes[1].id];
        store.notes[1].open = false;

        assert_eq!(store.trash(first, Timestamp::from_secs(10)), Some(true));
        assert_eq!(store.trash(second, Timestamp::from_secs(20)), Some(false));
        assert!(!store.notes[0].open);
        assert!(store.listed("").is_empty() && store.active().next().is_none());
        let trashed: Vec<_> = store.trashed().iter().map(|entry| entry.note.id).collect();
        assert_eq!(trashed, [second, first]);

        assert!(store.restore(first, true));
        assert_eq!(listed_texts(&store, ""), ["a"]);
        assert!(store.notes[0].open);
        assert_eq!(store.trash_len(), 1);
        assert_eq!(store.empty_trash(), 1);
        assert_eq!(store.notes.len(), 1);
    }

    #[test]
    fn purge_keeps_notes_when_the_clock_moved_back() {
        let mut store = store_of(&[("a", NoteColor::Yellow, None)]);
        let id = store.notes[0].id;
        store.trash(id, Timestamp::from_secs(1_000_000_000));
        assert_eq!(store.purge_trash(Timestamp::from_secs(5)), 0);
        assert_eq!(store.trash(NoteId(999), Timestamp::from_secs(0)), None);
    }

    #[test]
    fn new_notes_count_as_just_edited() {
        let before = Timestamp::now();
        let mut store = NoteStore::default();
        let id = store.create_note();
        let modified = store.get(id).and_then(|note| note.modified);
        assert!(modified.is_some_and(|modified| modified >= before));
    }
}
