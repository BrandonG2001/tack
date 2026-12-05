//! Pure text-editing operations on note markup: formatting toggles, list handling and
//! list normalization. All offsets are byte offsets into the note text.
//!
//! These functions know nothing about egui, which keeps them fast and unit-testable.

use std::borrow::Cow;
use std::ops::Range;

use crate::markup::{
    BULLET_MARKER, DONE_TASK_MARKER, INDENT, InlineStyle, LineTokens, ListKind, ListPrefix,
    TASK_MARKER, line_prefix_len, parse_list_prefix, parse_task_marker,
};

/// A text selection as byte offsets with `start <= end`. Empty when it is a plain caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    /// Lower byte offset.
    pub start: usize,
    /// Upper byte offset.
    pub end: usize,
}

impl Selection {
    /// Create a selection from two offsets given in any order.
    #[must_use]
    pub fn new(first: usize, second: usize) -> Self {
        Self {
            start: first.min(second),
            end: first.max(second),
        }
    }

    /// An empty selection (caret) at `position`.
    #[must_use]
    pub const fn caret(position: usize) -> Self {
        Self {
            start: position,
            end: position,
        }
    }

    /// `true` when nothing is selected.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// Which list style a toggle applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListStyle {
    /// `• ` items.
    Bulleted,
    /// `1. ` items.
    Numbered,
    /// `[ ] ` checklist items.
    Checklist,
}

/// Byte offset of the start of the line containing `position`.
fn line_start(text: &str, position: usize) -> usize {
    text[..position].rfind('\n').map_or(0, |index| index + 1)
}

/// Byte offset of the end (newline or end of text) of the line containing `position`.
fn line_end(text: &str, position: usize) -> usize {
    text[position..]
        .find('\n')
        .map_or(text.len(), |index| position + index)
}

/// Byte range of the full lines touched by `selection`, without the trailing newline.
///
/// # Returns
///
/// The combined range spanning from the first touched line's start to the last one's end.
#[must_use]
pub fn touched_line_span(text: &str, selection: Selection) -> Range<usize> {
    line_start(text, selection.start)..line_end(text, selection.end)
}

/// Byte ranges of each line touched by `selection`, without newlines.
fn touched_lines(text: &str, selection: Selection) -> Vec<Range<usize>> {
    let span = touched_line_span(text, selection);
    let mut start = span.start;
    text[span]
        .split('\n')
        .map(|line| {
            let range = start..start + line.len();
            start = range.end + 1;
            range
        })
        .collect()
}

/// Move `position` to account for replacing `edit` with `inserted` bytes.
///
/// Positions inside or at the start of the edited range move to the end of the inserted text.
const fn shift_position(position: usize, edit: &Range<usize>, inserted: usize) -> usize {
    if position < edit.start {
        position
    } else if position >= edit.end && position > edit.start {
        position + inserted - (edit.end - edit.start)
    } else {
        edit.start + inserted
    }
}

/// One text replacement: the byte range to replace and the text to put there.
///
/// `Cow<'static, str>` holds either a borrowed constant marker (no allocation) or an owned
/// string such as a list number.
type Edit = (Range<usize>, Cow<'static, str>);

/// Apply `edits` to `text` in one pass.
///
/// Editing a `String` in place moves every byte after the edit, so applying many edits one at a
/// time costs O(edits x length). Building the result once keeps it O(length).
///
/// # Arguments
///
/// * `text` - Text to modify in place
/// * `edits` - Non-overlapping edits sorted by position, with ranges in the original `text`
fn apply_edits(text: &mut String, edits: &[Edit]) {
    if edits.is_empty() {
        return;
    }
    let inserted: usize = edits.iter().map(|(_, replacement)| replacement.len()).sum();
    let removed: usize = edits.iter().map(|(range, _)| range.len()).sum();
    let mut output = String::with_capacity(text.len() + inserted - removed);
    let mut copied = 0;
    for (range, replacement) in edits {
        output.push_str(&text[copied..range.start]);
        output.push_str(replacement);
        copied = range.end;
    }
    output.push_str(&text[copied..]);
    *text = output;
}

/// Where `selection` ends up after [`apply_edits`] with the same `edits`.
///
/// Positions are shifted last edit first, so each edit's range is still in the coordinates
/// the positions are in when it is applied.
fn shift_selection(selection: Selection, edits: &[Edit]) -> Selection {
    edits
        .iter()
        .rev()
        .fold(selection, |selection, (range, replacement)| Selection {
            start: shift_position(selection.start, range, replacement.len()),
            end: shift_position(selection.end, range, replacement.len()),
        })
}

/// Apply `edits` to `text` and return `selection` moved to stay on the same text.
fn edit(text: &mut String, edits: &[Edit], selection: Selection) -> Selection {
    apply_edits(text, edits);
    shift_selection(selection, edits)
}

/// Whether marker runs of `before` and `after` bytes on each side imply `style` is applied.
///
/// `*` is shared by bold and italic: an odd run contains an italic marker, a run of two or more
/// contains a bold marker (`***x***` is both).
const fn runs_apply_style(before: usize, after: usize, style: InlineStyle) -> bool {
    run_holds_marker(before, style) && run_holds_marker(after, style)
}

/// Whether a run of `run` marker bytes contains a marker of `style`.
const fn run_holds_marker(run: usize, style: InlineStyle) -> bool {
    match style {
        InlineStyle::Italic => run % 2 == 1,
        InlineStyle::Bold
        | InlineStyle::Underline
        | InlineStyle::Strikethrough
        | InlineStyle::Code => run >= style.marker().len(),
    }
}

/// Number of consecutive `byte`s at the end of `text`.
fn trailing_run(text: &str, byte: u8) -> usize {
    text.bytes()
        .rev()
        .take_while(|&candidate| candidate == byte)
        .count()
}

/// The end of the closing `style` marker that starts at `caret`, if one does.
fn closing_marker_end(text: &str, caret: usize, style: InlineStyle) -> Option<usize> {
    let line_start = line_start(text, caret);
    let mut tokens = LineTokens::default();
    tokens.scan(&text[line_start..line_end(text, caret)]);
    // A style's markers come in pairs, opening then closing, so the closing ones are the
    // odd-numbered (counting from 0).
    tokens
        .markers
        .iter()
        .filter(|marker| marker.style == style)
        .skip(1)
        .step_by(2)
        .find(|marker| line_start + marker.start == caret)
        .map(|marker| line_start + marker.end())
}

/// Number of consecutive `byte`s at the start of `text`.
fn leading_run(text: &str, byte: u8) -> usize {
    text.bytes()
        .take_while(|&candidate| candidate == byte)
        .count()
}

/// Per-line content ranges of `selection`, excluding list/heading prefixes and surrounding
/// whitespace (markers cannot span lines or hug whitespace).
fn content_segments(text: &str, selection: Selection) -> Vec<Range<usize>> {
    touched_lines(text, selection)
        .into_iter()
        .filter_map(|line| {
            let prefix_end = line.start + line_prefix_len(&text[line.clone()]);
            let start = selection.start.max(prefix_end);
            let end = selection.end.min(line.end);
            if start >= end {
                return None;
            }
            let segment = &text[start..end];
            let trimmed_start = start + (segment.len() - segment.trim_start().len());
            let trimmed_end = start + segment.trim_end().len();
            (trimmed_start < trimmed_end).then_some(trimmed_start..trimmed_end)
        })
        .collect()
}

/// Shrink `segment` past markers it took in, so it can be detected as already styled.
///
/// Each side is looked at on its own: the user may have selected `**word**` instead of `word`,
/// or only `**wo`. A multi-line selection made by an earlier toggle also ends this way: it
/// takes in the closing marker of its first line and the opening one of its last. A side moves
/// inward only if the text just outside it has no marker of its own.
fn exclude_inner_markers(text: &str, segment: Range<usize>, style: InlineStyle) -> Range<usize> {
    let len = style.marker().len();
    let byte = style.marker().as_bytes()[0];
    let content = &text[segment.clone()];
    let start_inside = run_holds_marker(leading_run(content, byte), style)
        && !run_holds_marker(trailing_run(&text[..segment.start], byte), style);
    let end_inside = run_holds_marker(trailing_run(content, byte), style)
        && !run_holds_marker(leading_run(&text[segment.end..], byte), style);
    // `usize::from(bool)` is 1 for `true` and 0 for `false`, as `int(True)` is in Python.
    let start = segment.start + len * usize::from(start_inside);
    let end = segment.end - len * usize::from(end_inside);
    // A segment of nothing but markers is left alone rather than shrunk to nothing.
    if start < end { start..end } else { segment }
}

/// Toggle an inline style on the selection.
///
/// With an empty selection a marker pair is inserted and the caret placed between it; if the
/// caret already sits between markers of the style (as right after inserting a pair), they are
/// removed instead, and if it sits on the closing marker of a styled span, it moves past it.
/// If every selected line segment already has the style it is removed; otherwise it is added
/// to each. Toggling twice in a row gives back the original text.
///
/// # Arguments
///
/// * `text` - Note text to modify in place
/// * `selection` - Current selection
/// * `style` - Style to toggle
///
/// # Returns
///
/// The new selection covering the (un)styled content.
///
/// # Examples
///
/// ```
/// use tack::editing::{Selection, toggle_inline};
/// use tack::markup::InlineStyle;
///
/// let mut text = String::from("hello world");
/// let selection = toggle_inline(&mut text, Selection::new(0, 5), InlineStyle::Bold);
/// assert_eq!(text, "**hello** world");
/// assert_eq!(selection, Selection::new(2, 7));
/// ```
pub fn toggle_inline(text: &mut String, selection: Selection, style: InlineStyle) -> Selection {
    let marker = style.marker();
    let len = marker.len();
    let byte = marker.as_bytes()[0];
    if selection.is_empty() {
        let caret = selection.start;
        // Pressed again right after inserting a pair: take the empty pair back out.
        if runs_apply_style(
            trailing_run(&text[..caret], byte),
            leading_run(&text[caret..], byte),
            style,
        ) {
            text.replace_range(caret - len..caret + len, "");
            return Selection::caret(caret - len);
        }
        // Pressed at the end of a styled span (`**word|**`): step over the closing marker, so
        // what is typed next is plain, as in other editors.
        if let Some(after) = closing_marker_end(text, caret, style) {
            return Selection::caret(after);
        }
        text.insert_str(caret, marker);
        text.insert_str(caret, marker);
        return Selection::caret(caret + len);
    }

    let segments: Vec<Range<usize>> = content_segments(text, selection)
        .into_iter()
        .map(|segment| exclude_inner_markers(text, segment, style))
        .collect();
    let (Some(first), Some(last)) = (segments.first().cloned(), segments.last().cloned()) else {
        return selection;
    };
    let remove = segments.iter().all(|segment| {
        runs_apply_style(
            trailing_run(&text[..segment.start], byte),
            leading_run(&text[segment.end..], byte),
            style,
        )
    });

    // Each segment gets a marker on both sides (or loses the ones it has), in text order.
    let edits: Vec<Edit> = segments
        .iter()
        .flat_map(|segment| {
            if remove {
                [
                    (segment.start - len..segment.start, Cow::Borrowed("")),
                    (segment.end..segment.end + len, Cow::Borrowed("")),
                ]
            } else {
                [
                    (segment.start..segment.start, Cow::Borrowed(marker)),
                    (segment.end..segment.end, Cow::Borrowed(marker)),
                ]
            }
        })
        .collect();
    apply_edits(text, &edits);
    let preceding = 2 * len * (segments.len() - 1);
    if remove {
        Selection::new(first.start - len, last.end - len - preceding)
    } else {
        Selection::new(first.start + len, last.end + len + preceding)
    }
}

/// Toggle a bulleted or numbered list on every line touched by the selection.
///
/// If all non-blank touched lines already use `style` the markers are removed, otherwise each
/// line gets (or is converted to) the requested marker. Run [`normalize_lists`] afterwards to fix
/// numbering.
///
/// # Arguments
///
/// * `text` - Note text to modify in place
/// * `selection` - Current selection
/// * `style` - List style to toggle
///
/// # Returns
///
/// The selection adjusted for the inserted or removed markers.
pub fn toggle_list(text: &mut String, selection: Selection, style: ListStyle) -> Selection {
    let lines = touched_lines(text, selection);
    let multi_line = lines.len() > 1;
    let targets: Vec<Range<usize>> = lines
        .into_iter()
        .filter(|line| !multi_line || !text[line.clone()].trim().is_empty())
        .collect();
    let has_style = |line: &Range<usize>| {
        matches!(
            (
                parse_list_prefix(&text[line.clone()]).map(|prefix| prefix.kind),
                style
            ),
            (Some(ListKind::Bullet), ListStyle::Bulleted)
                | (Some(ListKind::Numbered(_)), ListStyle::Numbered)
                | (Some(ListKind::Task(_)), ListStyle::Checklist)
        )
    };
    let replacement = if targets.iter().all(has_style) {
        ""
    } else {
        match style {
            ListStyle::Bulleted => BULLET_MARKER,
            ListStyle::Numbered => "1. ",
            ListStyle::Checklist => TASK_MARKER,
        }
    };

    let edits: Vec<Edit> = targets
        .iter()
        .map(|line| {
            let line_text = &text[line.clone()];
            let (indent, marker_len) = parse_list_prefix(line_text).map_or_else(
                || {
                    (
                        line_text.len() - line_text.trim_start_matches([' ', '\t']).len(),
                        0,
                    )
                },
                |prefix| (prefix.indent, prefix.marker_len),
            );
            let marker_start = line.start + indent;
            (
                marker_start..marker_start + marker_len,
                Cow::Borrowed(replacement),
            )
        })
        .collect();
    edit(text, &edits, selection)
}

/// Handle Enter inside a list item: continue the list, or end it on an empty item.
///
/// # Arguments
///
/// * `text` - Note text to modify in place
/// * `selection` - Current selection; only an empty caret is handled
///
/// # Returns
///
/// The new caret, or `None` when the caret is not in a list item (the caller should then
/// insert a plain newline).
pub fn continue_list(text: &mut String, selection: Selection) -> Option<Selection> {
    if !selection.is_empty() {
        return None;
    }
    let caret = selection.start;
    let start = line_start(text, caret);
    let end = line_end(text, caret);
    let prefix = parse_list_prefix(&text[start..end])?;
    let content_start = start + prefix.content_start();

    if caret < content_start {
        // Caret sits on the marker: open a blank line above instead of splitting the marker.
        text.insert(start, '\n');
        return Some(Selection::caret(caret + 1));
    }
    if text[content_start..end].trim().is_empty() {
        // Enter on an empty item outdents it, or ends the list at the top level.
        if prefix.indent > 0 {
            return indent_lines(text, selection, true);
        }
        text.replace_range(start..end, "");
        return Some(Selection::caret(start));
    }

    let marker: Cow<'_, str> = match prefix.kind {
        ListKind::Bullet => Cow::Borrowed(BULLET_MARKER),
        ListKind::Numbered(number) => Cow::Owned(format!("{}. ", number.saturating_add(1))),
        // The next item starts unchecked, even after a checked one.
        ListKind::Task(_) => Cow::Borrowed(TASK_MARKER),
    };
    let insertion = format!("\n{}{marker}", &text[start..start + prefix.indent]);
    text.insert_str(caret, &insertion);
    Some(Selection::caret(caret + insertion.len()))
}

/// Check or uncheck the checklist item whose box is at `position`.
///
/// Clicking the box puts the caret just before, inside or just after `[ ]`, so all of those
/// positions count. The marker keeps its length, so no offsets move.
///
/// # Arguments
///
/// * `text` - Note text to modify in place
/// * `position` - Byte offset of the caret after the click
///
/// # Returns
///
/// `true` if an item was toggled.
///
/// # Examples
///
/// ```
/// use tack::editing::toggle_task_at;
///
/// let mut text = String::from("[ ] milk");
/// assert!(toggle_task_at(&mut text, 1));
/// assert_eq!(text, "[x] milk");
/// assert!(!toggle_task_at(&mut text, 6));
/// ```
pub fn toggle_task_at(text: &mut String, position: usize) -> bool {
    let start = line_start(text, position);
    let Some(ListPrefix {
        indent,
        kind: ListKind::Task(done),
        ..
    }) = parse_list_prefix(&text[start..line_end(text, position)])
    else {
        return false;
    };
    let box_start = start + indent;
    let box_end = box_start + TASK_MARKER.trim_end().len();
    if !(box_start..=box_end).contains(&position) {
        return false;
    }
    let marker = if done { TASK_MARKER } else { DONE_TASK_MARKER };
    text.replace_range(box_start..box_start + marker.len(), marker);
    true
}

/// Indent or outdent every list item touched by the selection by one level.
///
/// Numbered items that change level restart at `1.` so [`normalize_lists`] can number them
/// within their new level.
///
/// # Returns
///
/// The adjusted selection, or `None` when no touched line is a list item (the caller should
/// then let Tab behave normally).
pub fn indent_lines(text: &mut String, selection: Selection, outdent: bool) -> Option<Selection> {
    let items: Vec<(Range<usize>, ListPrefix)> = touched_lines(text, selection)
        .into_iter()
        .filter_map(|line| Some((line.clone(), parse_list_prefix(&text[line])?)))
        .collect();
    if items.is_empty() {
        return None;
    }
    let mut edits: Vec<Edit> = Vec::with_capacity(2 * items.len());
    for (line, prefix) in items {
        let removable = if text[line.clone()].starts_with('\t') {
            1
        } else {
            prefix.indent.min(INDENT.len())
        };
        // In text order: the indentation first, then the number after it.
        if !outdent {
            edits.push((line.start..line.start, Cow::Borrowed(INDENT)));
        } else if removable > 0 {
            edits.push((line.start..line.start + removable, Cow::Borrowed("")));
        } else {
            continue;
        }
        if let ListKind::Numbered(_) = prefix.kind {
            let number_start = line.start + prefix.indent;
            edits.push((
                number_start..number_start + prefix.marker_len - 2,
                Cow::Borrowed("1"),
            ));
        }
    }
    Some(edit(text, &edits, selection))
}

/// One nesting level tracked while renumbering: its indent and last number (if numbered).
#[derive(Debug, Clone, Copy)]
struct ListLevel {
    indent: usize,
    last_number: Option<u32>,
}

/// Normalize list markup after an edit.
///
/// * Converts Markdown bullets (`- ` and `* ` at line start) into `• `, and a bullet followed
///   by a checkbox (`- [ ] `) into a checklist item (`[ ] `).
/// * Renumbers each numbered list sequentially from its first item, per nesting level.
///
/// Runs in a single O(n) pass and allocates nothing when the text is already normalized.
///
/// # Arguments
///
/// * `text` - Note text to modify in place
/// * `selection` - Current selection, adjusted for any edits
///
/// # Returns
///
/// The adjusted selection, or `None` when no change was needed.
pub fn normalize_lists(text: &mut String, selection: Selection) -> Option<Selection> {
    let mut edits: Vec<Edit> = Vec::new();
    let mut levels: Vec<ListLevel> = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let rest = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - rest.len();
        let marker_start = line_start + indent;
        let bullet = ["- ", "* ", BULLET_MARKER]
            .into_iter()
            .find(|marker| rest.starts_with(marker));
        let item = match bullet {
            // A bullet followed by a checkbox ("- [ ] milk") is a checklist item: drop the
            // bullet. The `• ` case appears while typing, since `- ` is converted right away.
            Some(marker) if parse_task_marker(&rest[marker.len()..]).is_some() => {
                let end = marker_start + marker.len();
                edits.push((marker_start..end, Cow::Borrowed("")));
                Some((indent, ListKind::Task(false), TASK_MARKER.len()))
            }
            Some(marker) if marker != BULLET_MARKER => {
                let end = marker_start + marker.len();
                edits.push((marker_start..end, Cow::Borrowed(BULLET_MARKER)));
                Some((indent, ListKind::Bullet, marker.len()))
            }
            _ => parse_list_prefix(line)
                .map(|prefix| (prefix.indent, prefix.kind, prefix.marker_len)),
        };

        match item {
            None => levels.clear(),
            Some((indent, kind, marker_len)) => {
                while levels.last().is_some_and(|level| level.indent > indent) {
                    levels.pop();
                }
                let same_level = levels.last_mut().filter(|level| level.indent == indent);
                let previous_number = same_level.as_ref().and_then(|level| level.last_number);
                let number = match kind {
                    ListKind::Bullet | ListKind::Task(_) => None,
                    ListKind::Numbered(number) => {
                        let expected =
                            previous_number.map_or(number, |prev| prev.saturating_add(1));
                        if expected != number {
                            let number_start = line_start + indent;
                            edits.push((
                                number_start..number_start + marker_len - 2,
                                Cow::Owned(expected.to_string()),
                            ));
                        }
                        Some(expected)
                    }
                };
                match same_level {
                    Some(level) => level.last_number = number,
                    None => levels.push(ListLevel {
                        indent,
                        last_number: number,
                    }),
                }
            }
        }
        line_start += line.len() + 1;
    }

    (!edits.is_empty()).then(|| edit(text, &edits, selection))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Toggle `style` on `selection` twice, checking the text in between and at the end.
    fn toggle_twice(text: &str, selection: Selection, style: InlineStyle, styled: &str) {
        let mut edited = String::from(text);
        let once = toggle_inline(&mut edited, selection, style);
        assert_eq!(edited, styled);
        toggle_inline(&mut edited, once, style);
        assert_eq!(edited, text);
    }

    #[test]
    fn toggling_a_multi_line_selection_twice_undoes_it() {
        // Found by the property tests: the second toggle used to add `**` again.
        toggle_twice(
            "aa\naaa",
            Selection::new(0, 4),
            InlineStyle::Bold,
            "**aa**\n**a**aa",
        );
    }

    #[test]
    fn toggling_at_a_caret_twice_undoes_it() {
        toggle_twice("ab", Selection::caret(1), InlineStyle::Bold, "a****b");
        toggle_twice("ab", Selection::caret(1), InlineStyle::Underline, "a____b");
    }

    #[test]
    fn a_selection_taking_in_one_marker_counts_as_styled() {
        let mut text = String::from("**aa** rest");
        let selection = toggle_inline(&mut text, Selection::new(0, 4), InlineStyle::Bold);
        assert_eq!(text, "aa rest");
        assert_eq!(selection, Selection::new(0, 2));
    }

    #[test]
    fn selection_orders_offsets() {
        assert_eq!(Selection::new(5, 2), Selection { start: 2, end: 5 });
        assert!(Selection::caret(3).is_empty());
    }

    #[test]
    fn touched_span_covers_whole_lines() {
        let text = "ab\ncd\nef";
        assert_eq!(touched_line_span(text, Selection::new(4, 7)), 3..8);
    }

    #[test]
    fn shift_position_cases() {
        assert_eq!(shift_position(1, &(3..5), 1), 1);
        assert_eq!(shift_position(6, &(3..5), 1), 5);
        assert_eq!(shift_position(4, &(3..5), 1), 4);
        assert_eq!(shift_position(3, &(3..3), 2), 5);
    }

    #[test]
    fn apply_edits_replaces_inserts_and_deletes_in_one_pass() {
        let mut text = String::from("ab-cd-ef");
        let edits: Vec<Edit> = vec![
            (0..0, Cow::Borrowed(">")),
            (2..3, Cow::Borrowed("+")),
            (5..6, Cow::Borrowed("")),
            (8..8, Cow::Owned(String::from("<"))),
        ];
        apply_edits(&mut text, &edits);
        assert_eq!(text, ">ab+cdef<");
    }

    #[test]
    fn apply_edits_without_edits_keeps_text() {
        let mut text = String::from("same");
        apply_edits(&mut text, &[]);
        assert_eq!(text, "same");
    }

    #[test]
    fn shift_selection_follows_the_text() {
        // "ab-cd" with "--" inserted at 0 and the "-" at 2 removed: "--abcd".
        let edits: Vec<Edit> = vec![(0..0, Cow::Borrowed("--")), (2..3, Cow::Borrowed(""))];
        // The selection "cd" (3..5) moves to 4..6 in the result.
        assert_eq!(
            shift_selection(Selection::new(3, 5), &edits),
            Selection::new(4, 6)
        );
    }

    #[test]
    fn bold_wraps_every_line_of_a_large_note() {
        let mut text = "line\n".repeat(10_000);
        let end = text.len();
        toggle_inline(&mut text, Selection::new(0, end), InlineStyle::Bold);
        assert_eq!(text, "**line**\n".repeat(10_000));
    }

    #[test]
    fn bold_wraps_selection() {
        let mut text = String::from("hello world");
        let selection = toggle_inline(&mut text, Selection::new(0, 5), InlineStyle::Bold);
        assert_eq!(text, "**hello** world");
        assert_eq!(selection, Selection::new(2, 7));
    }

    #[test]
    fn bold_toggles_off() {
        let mut text = String::from("**hello** world");
        let selection = toggle_inline(&mut text, Selection::new(2, 7), InlineStyle::Bold);
        assert_eq!(text, "hello world");
        assert_eq!(selection, Selection::new(0, 5));
    }

    #[test]
    fn toggles_off_when_markers_are_selected() {
        let mut text = String::from("~~gone~~");
        toggle_inline(&mut text, Selection::new(0, 8), InlineStyle::Strikethrough);
        assert_eq!(text, "gone");
    }

    #[test]
    fn italic_inside_bold_adds_marker() {
        let mut text = String::from("**x**");
        toggle_inline(&mut text, Selection::new(2, 3), InlineStyle::Italic);
        assert_eq!(text, "***x***");
        toggle_inline(&mut text, Selection::new(3, 4), InlineStyle::Italic);
        assert_eq!(text, "**x**");
    }

    #[test]
    fn empty_selection_inserts_pair() {
        let mut text = String::from("ab");
        let selection = toggle_inline(&mut text, Selection::caret(1), InlineStyle::Code);
        assert_eq!(text, "a``b");
        assert_eq!(selection, Selection::caret(2));
    }

    #[test]
    fn shortcut_at_the_end_of_a_styled_span_steps_out_of_it() {
        // Ctrl+B, type, Ctrl+B, type: the second press ends the bold instead of adding `****`.
        let mut text = String::new();
        let mut caret = toggle_inline(&mut text, Selection::caret(0), InlineStyle::Bold);
        text.insert_str(caret.start, "bold");
        caret = Selection::caret(caret.start + 4);
        caret = toggle_inline(&mut text, caret, InlineStyle::Bold);
        text.insert_str(caret.start, " plain");
        assert_eq!(text, "**bold** plain");

        let mut text = String::from("a *b* c");
        assert_eq!(
            toggle_inline(&mut text, Selection::caret(4), InlineStyle::Italic),
            Selection::caret(5)
        );
        assert_eq!(text, "a *b* c");
    }

    #[test]
    fn shortcut_before_an_opening_marker_or_another_style_inserts_a_pair() {
        let mut text = String::from("**b**");
        toggle_inline(&mut text, Selection::caret(0), InlineStyle::Bold);
        assert_eq!(text, "******b**");

        let mut text = String::from("**b**");
        toggle_inline(&mut text, Selection::caret(3), InlineStyle::Underline);
        assert_eq!(text, "**b____**");
    }

    #[test]
    fn inline_style_wraps_each_line_and_skips_prefixes() {
        let mut text = String::from("\u{2022} one\n\u{2022} two ");
        let end = text.len();
        let selection = toggle_inline(&mut text, Selection::new(0, end), InlineStyle::Italic);
        assert_eq!(text, "\u{2022} *one*\n\u{2022} *two* ");
        assert_eq!(&text[selection.start..selection.end], "one*\n\u{2022} *two");
    }

    #[test]
    fn toggle_bullets_on_and_off() {
        let mut text = String::from("a\nb");
        let selection = toggle_list(&mut text, Selection::new(0, 3), ListStyle::Bulleted);
        assert_eq!(text, "\u{2022} a\n\u{2022} b");
        toggle_list(&mut text, selection, ListStyle::Bulleted);
        assert_eq!(text, "a\nb");
    }

    #[test]
    fn toggle_numbered_converts_bullets_and_renumbers() {
        let mut text = String::from("\u{2022} a\n\u{2022} b");
        let end = text.len();
        let selection = toggle_list(&mut text, Selection::new(0, end), ListStyle::Numbered);
        normalize_lists(&mut text, selection);
        assert_eq!(text, "1. a\n2. b");
    }

    #[test]
    fn toggle_list_skips_blank_lines_in_multi_line_selection() {
        let mut text = String::from("a\n\nb");
        let end = text.len();
        toggle_list(&mut text, Selection::new(0, end), ListStyle::Bulleted);
        assert_eq!(text, "\u{2022} a\n\n\u{2022} b");
    }

    #[test]
    fn toggle_checklist_on_and_off() {
        let mut text = String::from("a\n\u{2022} b");
        let end = text.len();
        let selection = toggle_list(&mut text, Selection::new(0, end), ListStyle::Checklist);
        assert_eq!(text, "[ ] a\n[ ] b");
        toggle_list(&mut text, selection, ListStyle::Checklist);
        assert_eq!(text, "a\nb");
    }

    #[test]
    fn enter_continues_checklist_unchecked() {
        let mut text = String::from("[x] a");
        let end = text.len();
        continue_list(&mut text, Selection::caret(end)).expect("list");
        assert_eq!(text, "[x] a\n[ ] ");
    }

    #[test]
    fn task_toggles_only_on_its_box() {
        let mut text = String::from("x\n  [ ] a");
        assert!(!toggle_task_at(&mut text, 0));
        assert!(!toggle_task_at(&mut text, 3));
        assert!(toggle_task_at(&mut text, 4));
        assert_eq!(text, "x\n  [x] a");
        assert!(toggle_task_at(&mut text, 7));
        assert_eq!(text, "x\n  [ ] a");
        assert!(!toggle_task_at(&mut text, 8));
    }

    #[test]
    fn normalize_turns_markdown_tasks_into_checklist_items() {
        let mut text = String::from("- [ ] a\n* [x] b\n\u{2022} [ ] c\n- d");
        normalize_lists(&mut text, Selection::caret(0)).expect("changed");
        assert_eq!(text, "[ ] a\n[x] b\n[ ] c\n\u{2022} d");
    }

    #[test]
    fn tasks_do_not_break_numbering() {
        let mut text = String::from("1. a\n    [ ] sub\n3. b");
        normalize_lists(&mut text, Selection::caret(0)).expect("changed");
        assert_eq!(text, "1. a\n    [ ] sub\n2. b");
    }

    #[test]
    fn enter_continues_bullets() {
        let mut text = String::from("\u{2022} a");
        let end = text.len();
        let selection = continue_list(&mut text, Selection::caret(end)).expect("list");
        assert_eq!(text, "\u{2022} a\n\u{2022} ");
        assert_eq!(selection, Selection::caret(text.len()));
    }

    #[test]
    fn enter_continues_numbers_with_indent() {
        let mut text = String::from("    9. a");
        let end = text.len();
        continue_list(&mut text, Selection::caret(end)).expect("list");
        assert_eq!(text, "    9. a\n    10. ");
    }

    #[test]
    fn enter_on_empty_item_ends_list() {
        let mut text = String::from("\u{2022} a\n\u{2022} ");
        let end = text.len();
        let selection = continue_list(&mut text, Selection::caret(end)).expect("list");
        assert_eq!(text, "\u{2022} a\n");
        assert_eq!(selection, Selection::caret(text.len()));
    }

    #[test]
    fn enter_on_empty_nested_item_outdents() {
        let mut text = String::from("    \u{2022} ");
        let end = text.len();
        continue_list(&mut text, Selection::caret(end)).expect("list");
        assert_eq!(text, "\u{2022} ");
    }

    #[test]
    fn enter_outside_list_is_ignored() {
        let mut text = String::from("plain");
        assert_eq!(continue_list(&mut text, Selection::caret(5)), None);
        assert_eq!(text, "plain");
    }

    #[test]
    fn enter_on_marker_opens_line_above() {
        let mut text = String::from("\u{2022} a");
        let selection = continue_list(&mut text, Selection::caret(0)).expect("list");
        assert_eq!(text, "\n\u{2022} a");
        assert_eq!(selection, Selection::caret(1));
    }

    #[test]
    fn tab_indents_and_restarts_numbering() {
        let mut text = String::from("1. a\n2. b");
        let selection = indent_lines(&mut text, Selection::caret(6), false).expect("list");
        normalize_lists(&mut text, selection);
        assert_eq!(text, "1. a\n    1. b");
        let selection = indent_lines(&mut text, Selection::caret(12), true).expect("list");
        normalize_lists(&mut text, selection);
        assert_eq!(text, "1. a\n2. b");
    }

    #[test]
    fn tab_outside_list_is_ignored() {
        let mut text = String::from("plain");
        assert_eq!(indent_lines(&mut text, Selection::caret(0), false), None);
    }

    #[test]
    fn normalize_converts_markdown_bullets() {
        let mut text = String::from("- a\n  * b");
        let selection = normalize_lists(&mut text, Selection::caret(3)).expect("changed");
        assert_eq!(text, "\u{2022} a\n  \u{2022} b");
        assert_eq!(selection, Selection::caret(5));
    }

    #[test]
    fn normalize_renumbers_per_level() {
        let mut text = String::from("1. a\n    5. x\n    7. y\n1. b\n\n4. new");
        normalize_lists(&mut text, Selection::caret(0)).expect("changed");
        assert_eq!(text, "1. a\n    5. x\n    6. y\n2. b\n\n4. new");
    }

    #[test]
    fn normalize_reports_no_change() {
        let mut text = String::from("1. a\n2. b\nplain");
        assert_eq!(normalize_lists(&mut text, Selection::caret(0)), None);
    }
}
