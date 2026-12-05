//! Exporting notes as Markdown files, one `.md` file per note.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::markup::{
    InlineStyle, LineTokens, ListKind, line_prefix_len, parse_heading, parse_list_prefix,
};
use crate::note::NoteStore;
use crate::storage::StorageError;

/// Name of the export folder; later exports add a number (`Tack export 2`).
const EXPORT_DIR: &str = "Tack export";

/// Longest file name stem written, in characters, well below every file system's limit.
const MAX_STEM_CHARS: usize = 60;

/// File names Windows reserves for devices, which cannot be used even with an extension.
const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Convert note markup into standard (GitHub-flavored) Markdown.
///
/// Notes already use Markdown syntax except for these differences, which are translated:
///
/// * `• ` bullets become `- `, and checklist items `[ ] ` become `- [ ] `.
/// * Underline (`__text__`) becomes `<u>text</u>`, since `__` means bold in Markdown.
/// * A line followed by another text line ends in `\`, a Markdown line break, because
///   Markdown would otherwise join the two lines into one paragraph.
///
/// # Examples
///
/// ```
/// use tack::export::to_markdown;
///
/// let note = "# Plan\nline one\nline two\n\u{2022} __today__\n[x] done";
/// assert_eq!(
///     to_markdown(note),
///     "# Plan\nline one\\\nline two\n- <u>today</u>\n- [x] done"
/// );
/// ```
#[must_use]
pub fn to_markdown(text: &str) -> String {
    // Each converted marker grows by a few bytes; this avoids most reallocations.
    let mut markdown = String::with_capacity(text.len() + text.len() / 8);
    let mut tokens = LineTokens::default();
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let content_start = line_prefix_len(line);
        push_prefix(&mut markdown, line, content_start);
        push_content(&mut markdown, &line[content_start..], &mut tokens);
        let Some(next) = lines.peek() else {
            break;
        };
        let joins_next_line = !line.trim().is_empty()
            && parse_heading(line).is_none()
            && !next.trim().is_empty()
            && line_prefix_len(next) == 0;
        if joins_next_line {
            markdown.push('\\');
        }
        markdown.push('\n');
    }
    markdown
}

/// Append the Markdown form of the heading or list marker that ends at `content_start`.
fn push_prefix(markdown: &mut String, line: &str, content_start: usize) {
    let list = parse_heading(line)
        .is_none()
        .then(|| parse_list_prefix(line))
        .flatten();
    let Some(prefix) = list else {
        // A heading marker (or nothing) is already Markdown.
        markdown.push_str(&line[..content_start]);
        return;
    };
    markdown.push_str(&line[..prefix.indent]);
    match prefix.kind {
        ListKind::Bullet => markdown.push_str("- "),
        ListKind::Numbered(_) => markdown.push_str(&line[prefix.indent..content_start]),
        ListKind::Task(false) => markdown.push_str("- [ ] "),
        ListKind::Task(true) => markdown.push_str("- [x] "),
    }
}

/// Append line content, turning underline markers into `<u>` tags.
fn push_content(markdown: &mut String, content: &str, tokens: &mut LineTokens) {
    tokens.scan(content);
    let mut position = 0;
    let mut open = false;
    let underlines = tokens
        .markers
        .iter()
        .filter(|marker| marker.style == InlineStyle::Underline);
    // Markers come in pairs, so they alternate between opening and closing.
    for marker in underlines {
        markdown.push_str(&content[position..marker.start]);
        markdown.push_str(if open { "</u>" } else { "<u>" });
        open = !open;
        position = marker.end();
    }
    markdown.push_str(&content[position..]);
}

/// A file name stem for a note titled `title` that is valid on Windows and Linux.
///
/// Characters not allowed in file names are dropped, the result is shortened to
/// [`MAX_STEM_CHARS`], and names Windows reserves (like `CON`) get a trailing `_`.
fn file_stem(title: &str) -> String {
    let allowed = |c: &char| {
        !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    };
    let stem: String = title.chars().filter(allowed).take(MAX_STEM_CHARS).collect();
    // Windows drops trailing dots and spaces from file names, which could merge two names.
    let stem = stem.trim().trim_end_matches('.').trim_end();
    if stem.is_empty() {
        String::from("Note")
    } else if RESERVED_NAMES
        .iter()
        .any(|name| name.eq_ignore_ascii_case(stem))
    {
        format!("{stem}_")
    } else {
        stem.to_owned()
    }
}

/// The first folder named [`EXPORT_DIR`] (then `Tack export 2`, `3`, ...) that does not exist
/// in `parent`, so an export never overwrites an earlier one.
fn new_export_dir(parent: &Path) -> PathBuf {
    let first = parent.join(EXPORT_DIR);
    if !first.exists() {
        return first;
    }
    (2_u32..)
        .map(|number| parent.join(format!("{EXPORT_DIR} {number}")))
        .find(|dir| !dir.exists())
        .expect("some numbered folder name is free")
}

/// Write every non-empty note that is not in the trash as a Markdown file into a new folder
/// inside `parent`.
///
/// Files are named after the note titles; notes with the same title get ` (2)`, ` (3)`, ...
///
/// # Arguments
///
/// * `store` - The notes to export
/// * `parent` - Folder in which the export folder is created, e.g. the user's documents
///
/// # Returns
///
/// The new export folder and the number of notes written to it.
///
/// # Errors
///
/// Returns [`StorageError::Io`] if the folder or a file cannot be written.
pub fn export_markdown(store: &NoteStore, parent: &Path) -> Result<(PathBuf, usize), StorageError> {
    let dir = new_export_dir(parent);
    fs::create_dir_all(&dir).map_err(|source| StorageError::Io {
        path: dir.clone(),
        source,
    })?;
    // Lowercased names already used: Windows file names ignore case.
    let mut used = HashSet::with_capacity(store.notes.len());
    let mut written = 0;
    for note in store.active().filter(|note| !note.text.trim().is_empty()) {
        let stem = file_stem(&note.title());
        let name = (1_u32..)
            .map(|number| match number {
                1 => format!("{stem}.md"),
                _ => format!("{stem} ({number}).md"),
            })
            .find(|name| used.insert(name.to_lowercase()))
            .expect("some numbered file name is free");
        let path = dir.join(name);
        fs::write(&path, to_markdown(&note.text))
            .map_err(|source| StorageError::Io { path, source })?;
        written += 1;
    }
    Ok((dir, written))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_lists_and_keeps_numbers_and_indent() {
        assert_eq!(
            to_markdown("\u{2022} a\n    \u{2022} b\n2. c\n    [ ] d"),
            "- a\n    - b\n2. c\n    - [ ] d"
        );
    }

    #[test]
    fn keeps_markdown_compatible_styles() {
        let text = "**b** *i* ~~s~~ `c__x__` https://a.io/__init__";
        assert_eq!(to_markdown(text), text);
    }

    #[test]
    fn breaks_lines_only_inside_paragraphs() {
        assert_eq!(
            to_markdown("# H\na\nb\n\nc\n\u{2022} d\ne"),
            "# H\na\\\nb\n\nc\n- d\\\ne"
        );
    }

    #[test]
    fn file_stems_are_safe_on_windows() {
        assert_eq!(file_stem("a/b: c?"), "ab c");
        assert_eq!(file_stem("con"), "con_");
        assert_eq!(file_stem("dots..."), "dots");
        assert_eq!(file_stem("***"), "Note");
        assert_eq!(file_stem(&"x".repeat(100)).len(), MAX_STEM_CHARS);
    }

    #[test]
    fn exports_each_note_once_with_unique_names() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = NoteStore::default();
        for text in ["Shopping\n\u{2022} milk", "shopping", "", "Work", "Trashed"] {
            let id = store.create_note();
            store.get_mut(id).expect("just created").text = String::from(text);
        }
        let trashed = store.notes[4].id;
        store.trash(trashed, crate::note::Timestamp::now());
        let (folder, written) = export_markdown(&store, dir.path()).expect("export");
        assert_eq!(written, 3);
        assert_eq!(folder, dir.path().join(EXPORT_DIR));
        let read = |name: &str| fs::read_to_string(folder.join(name)).expect(name);
        assert_eq!(read("Shopping.md"), "Shopping\n- milk");
        assert_eq!(read("shopping (2).md"), "shopping");
        assert_eq!(read("Work.md"), "Work");

        let (second, _) = export_markdown(&store, dir.path()).expect("export again");
        assert_eq!(second, dir.path().join(format!("{EXPORT_DIR} 2")));
    }
}
