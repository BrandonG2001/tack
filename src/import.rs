//! Importing Markdown (and plain text) files as notes: the reverse of [`crate::export`].

use std::path::Path;

use thiserror::Error;

use crate::markup::{InlineStyle, LineTokens, line_prefix_len, parse_heading};
use crate::note::{NoteId, NoteStore};

/// File extensions that are imported, compared ignoring case.
const EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];

/// Why a file could not be imported.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ImportError {
    /// The file is not a Markdown or text file, judging by its extension.
    #[error("{name} is not a Markdown or text file")]
    NotMarkdown {
        /// The file's name.
        name: String,
    },
    /// The file could not be read.
    #[error("could not read {name}: {reason}")]
    Unreadable {
        /// The file's name.
        name: String,
        /// What went wrong.
        reason: String,
    },
    /// The file is not UTF-8 text.
    #[error("{name} is not UTF-8 text")]
    NotUtf8 {
        /// The file's name.
        name: String,
    },
}

/// Convert standard Markdown into note markup, undoing [`crate::export::to_markdown`].
///
/// * `- `, `* ` and `+ ` bullets become `• `, and task items `- [ ] ` / `- [x] ` become
///   checklist items `[ ] ` / `[x] `.
/// * `<u>text</u>` becomes underline, `__text__`. Markdown's own `__text__` means bold, so it
///   becomes `**text**`.
/// * A `\` ending a text line followed by another text line (a Markdown line break) is
///   removed. Anywhere else, as on a line before a list or a blank line, it is a real
///   backslash and is kept.
///
/// Everything else (headings, numbered lists, other styles) is the same in both.
///
/// # Examples
///
/// ```
/// use tack::import::from_markdown;
///
/// let markdown = "# Plan\nline one\\\nline two\n- <u>today</u> __bold__\n- [x] done";
/// assert_eq!(
///     from_markdown(markdown),
///     "# Plan\nline one\nline two\n\u{2022} __today__ **bold**\n[x] done"
/// );
/// ```
#[must_use]
pub fn from_markdown(markdown: &str) -> String {
    let mut text = String::with_capacity(markdown.len());
    let mut tokens = LineTokens::default();
    // `split`, unlike `lines`, keeps a final empty line, so a note ending in a newline keeps it.
    // `peekable` lets each line look at the next one, like `itertools.pairwise` in Python.
    let mut lines = markdown
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .peekable();
    while let Some(line) = lines.next() {
        let line = match (line.strip_suffix('\\'), lines.peek()) {
            (Some(rest), Some(next)) if is_line_break(rest, next) => rest,
            _ => line,
        };
        let content = push_list_prefix(&mut text, line);
        push_inline(&mut text, content, &mut tokens);
        if lines.peek().is_some() {
            text.push('\n');
        }
    }
    text
}

/// Whether a `\` after `line` is a line break added by [`crate::export::to_markdown`], given
/// the `next` line: `line` is text (not blank, not a heading) and so is `next` (not blank, no
/// heading or list marker).
fn is_line_break(line: &str, next: &str) -> bool {
    let next_item = next.trim_start_matches([' ', '\t']);
    !line.trim().is_empty()
        && parse_heading(line).is_none()
        && !next.trim().is_empty()
        && line_prefix_len(next) == 0
        && !["- ", "* ", "+ "]
            .iter()
            .any(|bullet| next_item.starts_with(bullet))
}

/// Append `line`'s indent and list marker in note markup, returning the rest of the line.
fn push_list_prefix<'a>(text: &mut String, line: &'a str) -> &'a str {
    // Tabs count as indentation too, as in `parse_list_prefix`.
    let body = line.trim_start_matches([' ', '\t']);
    text.push_str(&line[..line.len() - body.len()]);
    let Some(item) = ["- ", "* ", "+ "]
        .iter()
        .find_map(|bullet| body.strip_prefix(bullet))
    else {
        return body;
    };
    let task = |marks: &[&str]| marks.iter().find_map(|mark| item.strip_prefix(mark));
    if let Some(rest) = task(&["[ ] "]) {
        text.push_str("[ ] ");
        rest
    } else if let Some(rest) = task(&["[x] ", "[X] "]) {
        text.push_str("[x] ");
        rest
    } else {
        text.push_str("\u{2022} ");
        item
    }
}

/// Append line content, turning Markdown `__bold__` into `**bold**` and `<u>` tags into
/// underline markers.
fn push_inline(text: &mut String, content: &str, tokens: &mut LineTokens) {
    // The note scanner reads `__` as underline, which in Markdown is bold. It already skips
    // `__` inside code and links, as Markdown does.
    tokens.scan(content);
    let mut position = 0;
    let bold = tokens
        .markers
        .iter()
        .filter(|marker| marker.style == InlineStyle::Underline);
    for marker in bold {
        push_underline_tags(text, &content[position..marker.start]);
        text.push_str("**");
        position = marker.end();
    }
    push_underline_tags(text, &content[position..]);
}

/// Append `segment`, replacing each `<u>` and `</u>` with the underline marker `__`.
fn push_underline_tags(text: &mut String, segment: &str) {
    let mut rest = segment;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let tag = &rest[start..];
        if let Some(after) = tag.strip_prefix("<u>").or_else(|| tag.strip_prefix("</u>")) {
            text.push_str("__");
            rest = after;
        } else {
            text.push('<');
            rest = &tag[1..];
        }
    }
    text.push_str(rest);
}

/// Whether `path` has a Markdown or text extension.
#[must_use]
pub fn is_importable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// Add a file's contents to `store` as a new, closed note.
///
/// # Arguments
///
/// * `store` - Where the note is added
/// * `path` - The file's path, used for its extension and in error messages
/// * `contents` - The file's bytes, or why they could not be read
///
/// # Returns
///
/// The id of the new note.
///
/// # Errors
///
/// Returns an [`ImportError`] if the file is not Markdown or text, cannot be read, or is not
/// UTF-8. Nothing is added then.
pub fn import_file(
    store: &mut NoteStore,
    path: &Path,
    contents: Result<Vec<u8>, String>,
) -> Result<NoteId, ImportError> {
    let name = || {
        path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    if !is_importable(path) {
        return Err(ImportError::NotMarkdown { name: name() });
    }
    let bytes = contents.map_err(|reason| ImportError::Unreadable {
        name: name(),
        reason,
    })?;
    let markdown = String::from_utf8(bytes).map_err(|_| ImportError::NotUtf8 { name: name() })?;
    let id = store.create_note();
    if let Some(note) = store.get_mut(id) {
        note.text = from_markdown(&markdown);
        // Imports can be many files at once: list them rather than open a window for each.
        note.open = false;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::to_markdown;

    #[test]
    fn export_then_import_gives_back_the_note() {
        let notes = [
            "# Plan\nline one\nline two\n\n\u{2022} __today__ and **bold**",
            "[ ] buy milk\n    [x] eggs\n2. step\n    \u{2022} nested",
            "*i* ~~s~~ `c__x__` https://a.io/__init__ a < b",
        ];
        for note in notes {
            assert_eq!(from_markdown(&to_markdown(note)), note);
        }
    }

    #[test]
    fn reads_common_markdown() {
        // `\\` before a text line is an escaped backslash: one `\` stays, and so does the line.
        // A `\` before a list item or the end is a real backslash, not a line break.
        let markdown = "* star\r\n+ plus\r\n- [X] done\r\nescaped \\\\\r\n---\\\r\n\ta\\\n\t- b\\";
        assert_eq!(
            from_markdown(markdown),
            "\u{2022} star\n\u{2022} plus\n[x] done\nescaped \\\n---\n\ta\\\n\t\u{2022} b\\"
        );
    }

    #[test]
    fn edge_cases_found_by_the_property_tests_round_trip() {
        // A final newline, a real backslash at the end of a line before a text line and before
        // a blank one, and a tab-indented checklist item.
        for note in ["a\n", "C:\\dir\\\nnext", "end \\\n\nnext", "\t[ ] tabbed"] {
            assert_eq!(from_markdown(&to_markdown(note)), note, "{note:?}");
        }
    }

    #[test]
    fn imports_markdown_and_text_files_as_closed_notes() {
        let mut store = NoteStore::default();
        let id = import_file(&mut store, Path::new("a/Plan.MD"), Ok(b"- item".to_vec()))
            .expect("markdown");
        let note = store.get(id).expect("added");
        assert_eq!(note.text, "\u{2022} item");
        assert!(!note.open);
        assert!(import_file(&mut store, Path::new("todo.txt"), Ok(Vec::new())).is_ok());
    }

    #[test]
    fn rejects_other_files_without_adding_notes() {
        let mut store = NoteStore::default();
        let cases = [
            (
                "photo.png",
                Ok(Vec::new()),
                "photo.png is not a Markdown or text file",
            ),
            (
                "gone.md",
                Err(String::from("denied")),
                "could not read gone.md: denied",
            ),
            ("bad.md", Ok(vec![0xFF, 0xFE]), "bad.md is not UTF-8 text"),
        ];
        for (path, contents, message) in cases {
            let error = import_file(&mut store, Path::new(path), contents).expect_err(path);
            assert_eq!(error.to_string(), message);
        }
        assert!(store.notes.is_empty());
    }
}
