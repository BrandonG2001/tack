//! Property tests ("fuzzing") for the text code: notes are arbitrary text, and a panic in the
//! markup scanner, an edit or the Markdown conversion ends the app.
//!
//! `proptest` generates hundreds of random notes per test, biased towards the characters the
//! markup gives meaning to, and shrinks any failure to a minimal example. It is like Python's
//! `hypothesis`.

use proptest::prelude::*;
use tack::editing::{
    ListStyle, Selection, continue_list, indent_lines, normalize_lists, toggle_inline, toggle_list,
    toggle_task_at,
};
use tack::export::to_markdown;
use tack::import::from_markdown;
use tack::markup::{InlineStyle, layout_job, link_at};
use tack::theme::AppTheme;

/// Characters a note is built from: markup characters, list and heading markers, digits,
/// whitespace, and 2, 3 and 4 byte UTF-8 characters to catch offsets that split a character.
const ALPHABET: &[char] = &[
    'a',
    'b',
    ' ',
    ' ',
    '\n',
    '\n',
    '\t',
    '*',
    '*',
    '_',
    '_',
    '~',
    '~',
    '`',
    '#',
    '[',
    ']',
    'x',
    'X',
    '.',
    '-',
    '+',
    '1',
    '9',
    '0',
    '<',
    '>',
    'u',
    '/',
    '\\',
    ':',
    'h',
    't',
    'p',
    's',
    '\u{2022}',
    '\u{e9}',
    '\u{4e2d}',
    '\u{10348}',
];

/// Every inline style, in toolbar order.
const STYLES: [InlineStyle; 5] = [
    InlineStyle::Bold,
    InlineStyle::Italic,
    InlineStyle::Underline,
    InlineStyle::Strikethrough,
    InlineStyle::Code,
];

/// Every list style.
const LIST_STYLES: [ListStyle; 3] = [
    ListStyle::Bulleted,
    ListStyle::Numbered,
    ListStyle::Checklist,
];

/// A note of up to 80 characters from [`ALPHABET`], with links mixed in now and then.
fn note() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        8 => proptest::sample::select(ALPHABET).prop_map(String::from),
        1 => Just(String::from("https://a.io/x_y ")),
        1 => Just(String::from("- [ ] ")),
        1 => Just(String::from("12. ")),
    ];
    proptest::collection::vec(piece, 0..80).prop_map(|pieces| pieces.concat())
}

/// A note and a selection on character boundaries inside it, as the editor produces.
fn note_and_selection() -> impl Strategy<Value = (String, Selection)> {
    with_selection(note())
}

/// A note from [`note`] with every character in `excluded` taken out.
fn note_without(excluded: &'static [char]) -> impl Strategy<Value = String> {
    note().prop_map(move |text| text.chars().filter(|c| !excluded.contains(c)).collect())
}

/// Each note from `notes`, with a selection on character boundaries inside it.
fn with_selection(
    notes: impl Strategy<Value = String>,
) -> impl Strategy<Value = (String, Selection)> {
    (notes, any::<usize>(), any::<usize>()).prop_map(|(text, first, second)| {
        let selection = Selection::new(boundary(&text, first), boundary(&text, second));
        (text, selection)
    })
}

/// A character boundary of `text`, picked by `seed`.
fn boundary(text: &str, seed: usize) -> usize {
    // `char_indices` gives each character's byte offset; the end of the text is one more.
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain([text.len()])
        .collect();
    boundaries[seed % boundaries.len()]
}

/// Check that `selection` is a valid selection of `text`.
fn assert_valid(text: &str, selection: Selection) -> Result<(), TestCaseError> {
    prop_assert!(selection.start <= selection.end, "{selection:?}");
    prop_assert!(selection.end <= text.len(), "{selection:?} in {text:?}");
    prop_assert!(
        text.is_char_boundary(selection.start),
        "{selection:?} in {text:?}"
    );
    prop_assert!(
        text.is_char_boundary(selection.end),
        "{selection:?} in {text:?}"
    );
    Ok(())
}

// Each test runs 256 random cases; set `PROPTEST_CASES` to run more, e.g. 100000 for a deep run.
proptest! {
    #[test]
    fn styling_covers_every_byte_once((text, selection) in note_and_selection()) {
        let theme = AppTheme::Dark.markup_theme(None);
        let reveal = Some(selection.start..selection.end);
        let job = layout_job(&text, &theme, reveal, 200.0);
        prop_assert_eq!(&job.text, &text);
        // Sections must tile the text exactly, or the cursor would land in the wrong place.
        let mut covered = 0;
        for section in &job.sections {
            // `.0` unwraps egui's `ByteIndex` newtype to the plain number inside.
            prop_assert_eq!(section.byte_range.start.0, covered);
            covered = section.byte_range.end.0;
        }
        prop_assert_eq!(covered, text.len());
    }

    #[test]
    fn inline_toggles_keep_selections_valid((text, selection) in note_and_selection()) {
        for style in STYLES {
            let mut edited = text.clone();
            let toggled = toggle_inline(&mut edited, selection, style);
            assert_valid(&edited, toggled)?;
        }
    }

    #[test]
    fn list_edits_keep_selections_valid((text, selection) in note_and_selection()) {
        for style in LIST_STYLES {
            let mut edited = text.clone();
            let toggled = toggle_list(&mut edited, selection, style);
            assert_valid(&edited, toggled)?;
        }
        for outdent in [false, true] {
            let mut edited = text.clone();
            if let Some(indented) = indent_lines(&mut edited, selection, outdent) {
                assert_valid(&edited, indented)?;
            }
        }
        let mut edited = text.clone();
        if let Some(continued) = continue_list(&mut edited, Selection::caret(selection.end)) {
            assert_valid(&edited, continued)?;
        }
        let mut edited = text.clone();
        toggle_task_at(&mut edited, selection.start);
        prop_assert_eq!(edited.len(), text.len(), "a checkbox keeps its length");
    }

    #[test]
    fn normalizing_lists_is_idempotent((text, selection) in note_and_selection()) {
        let mut edited = text.clone();
        let normalized = normalize_lists(&mut edited, selection).unwrap_or(selection);
        assert_valid(&edited, normalized)?;
        let again = edited.clone();
        prop_assert_eq!(normalize_lists(&mut edited, normalized), None);
        prop_assert_eq!(edited, again);
    }

    #[test]
    fn links_found_are_inside_the_text((text, selection) in note_and_selection()) {
        if let Some(link) = link_at(&text, selection.start) {
            prop_assert!(link.contains(&selection.start) || link.end == selection.start);
            assert_valid(&text, Selection::new(link.start, link.end))?;
        }
    }

    #[test]
    fn markdown_conversion_never_panics(text in note()) {
        let markdown = to_markdown(&text);
        let _ = from_markdown(&markdown);
        let _ = from_markdown(&text);
    }

    #[test]
    fn toggling_a_style_twice_gives_back_the_text(
        (text, selection) in with_selection(note_without(&['*', '_', '~', '`']))
    ) {
        // Notes without marker characters: next to an existing `*`, an italic marker merges
        // into `**`, which the markup cannot tell apart from bold.
        for style in STYLES {
            let mut edited = text.clone();
            let once = toggle_inline(&mut edited, selection, style);
            toggle_inline(&mut edited, once, style);
            prop_assert_eq!(&edited, &text, "{:?} on {:?}", style, selection);
        }
    }

    #[test]
    fn export_then_import_gives_back_the_note(text in note_without(&['+', '<'])) {
        // Without `+ ` (a Markdown bullet) and `<u>` (an underline tag) typed as plain text,
        // which import rightly reads as markup. Stored notes are always normalized.
        let mut text = text;
        normalize_lists(&mut text, Selection::default());
        prop_assert_eq!(from_markdown(&to_markdown(&text)), text);
    }
}
