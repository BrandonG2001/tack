//! Importing Markdown (and plain text) files as notes: the reverse of [`crate::export`].

use std::path::Path;

use thiserror::Error;

use crate::markup::{InlineStyle, LineTokens};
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
/// * A `\` ending a line (a Markdown line break) is removed.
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
    // `lines` also removes the `\r` of Windows line endings.
    for (index, line) in markdown.lines().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        // A single trailing `\` is a line break; `\\` is an escaped backslash.
        let line = match line.strip_suffix('\\') {
            Some(rest) if !rest.ends_with('\\') => rest,
            _ => line,
        };
        let content = push_list_prefix(&mut text, line);
        push_inline(&mut text, content, &mut tokens);
    }
    text
}

/// Append `line`'s indent and list marker in note markup, returning the rest of the line.
fn push_list_prefix<'a>(text: &mut String, line: &'a str) -> &'a str {
    let body = line.trim_start_matches(' ');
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
        let markdown = "* star\r\n+ plus\r\n- [X] done\r\nescaped \\\\\r\n---";
        assert_eq!(
            from_markdown(markdown),
            "\u{2022} star\n\u{2022} plus\n[x] done\nescaped \\\\\n---"
        );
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
