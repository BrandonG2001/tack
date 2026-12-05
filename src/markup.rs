//! Parsing of the lightweight note markup and conversion into styled egui layout jobs.
//!
//! Notes are stored as plain text using a small Markdown-like syntax, which keeps storage tiny
//! and lets the editor stay a plain text buffer:
//!
//! | Syntax            | Result          |
//! |-------------------|-----------------|
//! | `**text**`        | bold            |
//! | `*text*`          | italic          |
//! | `__text__`        | underline       |
//! | `~~text~~`        | strikethrough   |
//! | `` `text` ``      | inline code     |
//! | `# ` / `## ` ...  | heading (1-3)   |
//! | `• item`          | bulleted list   |
//! | `1. item`         | numbered list   |
//! | `[ ] item`        | checklist item  |
//! | `[x] item`        | checked item    |
//! | `https://...`     | link            |
//!
//! Formatting markers are drawn dimmed on the lines that contain the text cursor and collapsed
//! to near-zero width everywhere else, so the note reads like rich text while remaining easy to
//! edit.

use std::ops::Range;

use eframe::egui::{
    Color32, FontFamily, FontId, Stroke,
    text::{ByteIndex, LayoutJob, LayoutSection, TextFormat},
};

/// Text inserted at the start of a bulleted list item.
pub const BULLET_MARKER: &str = "\u{2022} ";

/// Indentation added per list nesting level.
pub const INDENT: &str = "    ";

/// Font size multipliers for heading levels 1, 2 and 3.
const HEADING_SCALE: [f32; 3] = [1.5, 1.3, 1.15];

/// Font size used to visually collapse formatting markers on lines without the cursor.
const HIDDEN_MARKER_SIZE: f32 = 0.1;

/// Text inserted at the start of an unchecked checklist item.
pub const TASK_MARKER: &str = "[ ] ";

/// Text at the start of a checked checklist item (`[X] ` is read as checked too).
pub const DONE_TASK_MARKER: &str = "[x] ";

/// The kind of list a line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// A `• ` bulleted item.
    Bullet,
    /// A `N. ` numbered item carrying its number.
    Numbered(u32),
    /// A `[ ] ` or `[x] ` checklist item; `true` when checked.
    Task(bool),
}

/// Parse a checklist marker at the start of `text`.
///
/// # Returns
///
/// `Some(true)` for `[x] ` or `[X] `, `Some(false)` for `[ ] `, `None` otherwise.
#[must_use]
pub fn parse_task_marker(text: &str) -> Option<bool> {
    match text.as_bytes().get(..TASK_MARKER.len())? {
        b"[ ] " => Some(false),
        b"[x] " | b"[X] " => Some(true),
        _ => None,
    }
}

/// Location of a list marker at the start of a line (all values are byte lengths).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListPrefix {
    /// Bytes of leading spaces/tabs before the marker.
    pub indent: usize,
    /// Bytes of the marker itself including its trailing space (e.g. `"12. "` is 4).
    pub marker_len: usize,
    /// Bullet or numbered.
    pub kind: ListKind,
}

impl ListPrefix {
    /// Byte offset (relative to the line start) where the item's content begins.
    #[must_use]
    pub const fn content_start(&self) -> usize {
        self.indent + self.marker_len
    }
}

/// Parse a list marker at the start of `line`.
///
/// # Arguments
///
/// * `line` - A single line of text without its trailing newline
///
/// # Returns
///
/// The marker position and kind, or `None` if the line is not a list item.
///
/// # Examples
///
/// ```
/// use tack::markup::{ListKind, parse_list_prefix};
///
/// let prefix = parse_list_prefix("  3. milk").expect("a numbered item");
/// assert_eq!(prefix.kind, ListKind::Numbered(3));
/// assert_eq!(prefix.content_start(), 5);
/// ```
#[must_use]
pub fn parse_list_prefix(line: &str) -> Option<ListPrefix> {
    let rest = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - rest.len();
    if rest.starts_with(BULLET_MARKER) {
        return Some(ListPrefix {
            indent,
            marker_len: BULLET_MARKER.len(),
            kind: ListKind::Bullet,
        });
    }
    if let Some(done) = parse_task_marker(rest) {
        return Some(ListPrefix {
            indent,
            marker_len: TASK_MARKER.len(),
            kind: ListKind::Task(done),
        });
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=9).contains(&digits) || !rest[digits..].starts_with(". ") {
        return None;
    }
    // `.ok()?` converts the parse `Result` into an `Option` and returns early on failure.
    let number = rest[..digits].parse().ok()?;
    Some(ListPrefix {
        indent,
        marker_len: digits + 2,
        kind: ListKind::Numbered(number),
    })
}

/// Parse a heading marker (`# `, `## ` or `### `) at the start of `line`.
///
/// # Returns
///
/// `(level, marker_len)` where `level` is 1-3, or `None` if the line is not a heading.
#[must_use]
pub fn parse_heading(line: &str) -> Option<(usize, usize)> {
    let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
    ((1..=3).contains(&hashes) && line[hashes..].starts_with(' ')).then_some((hashes, hashes + 1))
}

/// Byte length of the structural prefix (heading or list marker) at the start of `line`.
///
/// Inline formatting is never applied inside this prefix.
#[must_use]
pub fn line_prefix_len(line: &str) -> usize {
    parse_heading(line)
        .map(|(_, len)| len)
        .or_else(|| parse_list_prefix(line).map(|prefix| prefix.content_start()))
        .unwrap_or(0)
}

/// An inline text style toggled by a pair of markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineStyle {
    /// `**bold**`
    Bold,
    /// `*italic*`
    Italic,
    /// `__underline__`
    Underline,
    /// `~~strikethrough~~`
    Strikethrough,
    /// `` `code` ``
    Code,
}

impl InlineStyle {
    /// The marker text that opens and closes this style.
    #[must_use]
    pub const fn marker(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Underline => "__",
            Self::Strikethrough => "~~",
            Self::Code => "`",
        }
    }

    /// Bit used for this style inside a [`StyleSet`].
    const fn bit(self) -> u8 {
        // `as u8` on a fieldless enum yields its declaration index (0, 1, 2, ...).
        1 << self as u8
    }
}

/// A compact set of active inline styles (one bit per [`InlineStyle`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StyleSet(u8);

impl StyleSet {
    const fn contains(self, style: InlineStyle) -> bool {
        self.0 & style.bit() != 0
    }

    const fn toggled(self, style: InlineStyle) -> Self {
        Self(self.0 ^ style.bit())
    }
}

/// A validated formatting marker found inside a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Marker {
    /// Byte offset relative to the scanned text.
    pub(crate) start: usize,
    /// The style this marker opens or closes.
    pub(crate) style: InlineStyle,
}

impl Marker {
    /// Byte offset just past the marker.
    pub(crate) const fn end(self) -> usize {
        self.start + self.style.marker().len()
    }
}

/// Returns `true` when a marker spanning `start..end` is surrounded by whitespace (or the line
/// edges) on both sides, in which case it is literal text, e.g. the `*` in `2 * 3`.
fn is_isolated(line: &str, start: usize, end: usize) -> bool {
    let before = line[..start].chars().next_back();
    let after = line[end..].chars().next();
    before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace)
}

/// URL schemes recognized as links.
const LINK_SCHEMES: [&str; 2] = ["https://", "http://"];

/// Characters that end the sentence or formatting around a link rather than the link itself,
/// e.g. the `.` in `see https://a.io.` or the `**` in `**https://a.io**`.
const LINK_TRAILING_CHARS: [char; 14] = [
    '.', ',', ';', ':', '!', '?', ')', ']', '\'', '"', '*', '_', '~', '`',
];

/// Byte length of the link at the start of `text`, or `None` if it does not start with one.
///
/// A link runs to the next whitespace, minus trailing sentence punctuation.
fn link_len(text: &str) -> Option<usize> {
    let scheme = LINK_SCHEMES
        .into_iter()
        .find(|scheme| text.starts_with(scheme))?;
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let len = text[..end].trim_end_matches(LINK_TRAILING_CHARS).len();
    // A bare scheme such as `https://` is not a link yet.
    (len > scheme.len()).then_some(len)
}

/// Formatting markers and links found in one line, with buffers reused from line to line.
#[derive(Debug, Default)]
pub(crate) struct LineTokens {
    /// Paired formatting markers, in order.
    pub(crate) markers: Vec<Marker>,
    /// Byte ranges of links, in order. Links never contain markers.
    pub(crate) links: Vec<Range<usize>>,
}

impl LineTokens {
    /// Find all paired formatting markers and links in a single line.
    ///
    /// Runs in O(n): one scan to tokenize, then unpaired trailing markers are discarded so a
    /// stray `*` never styles the rest of the line. Markers inside a code span or a link (where
    /// `__` or `*` are part of the address) are ignored.
    ///
    /// # Arguments
    ///
    /// * `line` - Text of one line (no newline); the previous line's tokens are cleared first
    pub(crate) fn scan(&mut self, line: &str) {
        let Self { markers, links } = self;
        markers.clear();
        links.clear();
        let bytes = line.as_bytes();
        let mut counts = [0_usize; 4];
        let mut index = 0;
        while index < bytes.len() {
            let next = bytes.get(index + 1).copied();
            let style = match bytes[index] {
                b'`' => {
                    // Code spans are only formed when a closing backtick exists on the same line.
                    if let Some(close) = line[index + 1..].find('`') {
                        let close = index + 1 + close;
                        markers.push(Marker {
                            start: index,
                            style: InlineStyle::Code,
                        });
                        markers.push(Marker {
                            start: close,
                            style: InlineStyle::Code,
                        });
                        index = close + 1;
                    } else {
                        index += 1;
                    }
                    continue;
                }
                // A link starts a word: `xhttps://` is not one.
                b'h' if !line[..index]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric) =>
                {
                    match link_len(&line[index..]) {
                        Some(len) => {
                            links.push(index..index + len);
                            index += len;
                        }
                        None => index += 1,
                    }
                    continue;
                }
                b'*' if next == Some(b'*') => InlineStyle::Bold,
                b'*' => InlineStyle::Italic,
                b'_' if next == Some(b'_') => InlineStyle::Underline,
                b'~' if next == Some(b'~') => InlineStyle::Strikethrough,
                _ => {
                    index += 1;
                    continue;
                }
            };
            let end = index + style.marker().len();
            if !is_isolated(line, index, end) {
                markers.push(Marker {
                    start: index,
                    style,
                });
                counts[style as usize] += 1;
            }
            index = end;
        }
        for style in [
            InlineStyle::Bold,
            InlineStyle::Italic,
            InlineStyle::Underline,
            InlineStyle::Strikethrough,
        ] {
            if counts[style as usize] % 2 == 1
                && let Some(position) = markers.iter().rposition(|marker| marker.style == style)
            {
                markers.remove(position);
            }
        }
    }
}

/// Find the link at `position`, e.g. under the mouse pointer.
///
/// # Arguments
///
/// * `text` - The full note text
/// * `position` - A byte offset on a character boundary; the end of a link counts as on it
///
/// # Returns
///
/// The link's byte range in `text`, or `None` if there is no link at `position`.
///
/// # Examples
///
/// ```
/// use tack::markup::link_at;
///
/// let text = "see https://example.com.";
/// assert_eq!(link_at(text, 10), Some(4..23));
/// assert_eq!(link_at(text, 1), None);
/// ```
#[must_use]
pub fn link_at(text: &str, position: usize) -> Option<Range<usize>> {
    let line_start = text[..position].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[position..]
        .find('\n')
        .map_or(text.len(), |index| position + index);
    let line = &text[line_start..line_end];
    let content_start = line_start + line_prefix_len(line);
    let mut tokens = LineTokens::default();
    tokens.scan(&text[content_start..line_end]);
    tokens
        .links
        .into_iter()
        .map(|link| content_start + link.start..content_start + link.end)
        .find(|link| (link.start..=link.end).contains(&position))
}

/// Thickness of underlines and strikethroughs for text of `size` points.
fn decoration_width(size: f32) -> f32 {
    (size / 14.0).max(1.0)
}

/// Colors and fonts used to render note markup.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkupTheme {
    /// Base body font size in points.
    pub font_size: f32,
    /// Regular text color.
    pub text_color: Color32,
    /// Color for bold text and headings.
    pub strong_color: Color32,
    /// Color of revealed formatting markers.
    pub marker_color: Color32,
    /// Color of bullets and list numbers.
    pub accent_color: Color32,
    /// Background behind inline code.
    pub code_background: Color32,
    /// Font family with real bold glyphs, if one could be loaded from the system.
    pub bold_family: Option<FontFamily>,
}

impl MarkupTheme {
    /// Text format for content with the given active styles.
    fn text_format(&self, size: f32, styles: StyleSet) -> TextFormat {
        let code = styles.contains(InlineStyle::Code);
        let bold = styles.contains(InlineStyle::Bold);
        let family = match (code, bold, &self.bold_family) {
            (true, _, _) => FontFamily::Monospace,
            // `.clone()` on a `FontFamily::Name` only bumps an `Arc` reference count.
            (false, true, Some(bold_family)) => bold_family.clone(),
            (false, _, _) => FontFamily::Proportional,
        };
        let color = if bold {
            self.strong_color
        } else {
            self.text_color
        };
        let line = Stroke::new(decoration_width(size), color);
        TextFormat {
            font_id: FontId::new(size, family),
            color,
            background: if code {
                self.code_background
            } else {
                Color32::TRANSPARENT
            },
            italics: styles.contains(InlineStyle::Italic),
            underline: if styles.contains(InlineStyle::Underline) {
                line
            } else {
                Stroke::NONE
            },
            strikethrough: if styles.contains(InlineStyle::Strikethrough) {
                line
            } else {
                Stroke::NONE
            },
            ..TextFormat::default()
        }
    }

    /// Text format for a formatting marker, either dimmed or collapsed.
    fn marker_format(&self, size: f32, revealed: bool) -> TextFormat {
        let (size, color) = if revealed {
            (size, self.marker_color)
        } else {
            (HIDDEN_MARKER_SIZE, Color32::TRANSPARENT)
        };
        TextFormat {
            font_id: FontId::proportional(size),
            color,
            ..TextFormat::default()
        }
    }

    /// Text format for a link: the content style, in the accent color and underlined.
    fn link_format(&self, size: f32, styles: StyleSet) -> TextFormat {
        TextFormat {
            color: self.accent_color,
            underline: Stroke::new(decoration_width(size), self.accent_color),
            ..self.text_format(size, styles)
        }
    }

    /// Text format for a bullet or list number.
    fn list_format(&self, size: f32) -> TextFormat {
        TextFormat {
            font_id: FontId::proportional(size),
            color: self.accent_color,
            ..TextFormat::default()
        }
    }
}

/// Append a section, merging it into the previous one when formats match.
///
/// Merging keeps the number of sections (and thus layout work) proportional to the number of
/// style changes instead of the number of markers.
fn push_section(job: &mut LayoutJob, byte_range: Range<usize>, format: TextFormat) {
    if byte_range.is_empty() {
        return;
    }
    let (start, end) = (ByteIndex(byte_range.start), ByteIndex(byte_range.end));
    if let Some(last) = job.sections.last_mut()
        && last.byte_range.end == start
        && last.format == format
    {
        last.byte_range.end = end;
        return;
    }
    job.sections.push(LayoutSection {
        leading_space: 0.0,
        byte_range: start..end,
        format,
    });
}

/// What is needed to lay out the text between the markers of one line.
struct LineText<'a> {
    theme: &'a MarkupTheme,
    /// Font size of the line (headings are larger).
    size: f32,
    /// Byte offset of the line's content in the note.
    offset: usize,
    /// The line's links, relative to its content and sorted.
    links: &'a [Range<usize>],
}

impl LineText<'_> {
    /// Append the content text in `range` (relative to the line content), styling the parts
    /// covered by links as links.
    ///
    /// Links never contain markers, so a link is always inside one such range.
    fn push(&self, job: &mut LayoutJob, range: Range<usize>, styles: StyleSet) {
        // Binary search for the first link in `range` instead of rescanning every link.
        let first = self.links.partition_point(|link| link.start < range.start);
        let links = self.links[first..]
            .iter()
            .take_while(|link| link.end <= range.end);
        let mut position = range.start;
        for link in links {
            self.push_section(
                job,
                position..link.start,
                self.theme.text_format(self.size, styles),
            );
            self.push_section(job, link.clone(), self.theme.link_format(self.size, styles));
            position = link.end;
        }
        self.push_section(
            job,
            position..range.end,
            self.theme.text_format(self.size, styles),
        );
    }

    /// [`push_section`] with `range` relative to the line content.
    fn push_section(&self, job: &mut LayoutJob, range: Range<usize>, format: TextFormat) {
        push_section(
            job,
            self.offset + range.start..self.offset + range.end,
            format,
        );
    }
}

/// Convert note text into a styled [`LayoutJob`] for the editor.
///
/// Every byte of `text` is covered by exactly one section so cursor positions in the editor map
/// one-to-one onto the stored text.
///
/// # Arguments
///
/// * `text` - The full note text
/// * `theme` - Fonts and colors to use
/// * `reveal` - Byte range of lines whose markers should be shown (the cursor's lines);
///   `None` hides markers everywhere
/// * `wrap_width` - Maximum line width in points before wrapping
///
/// # Returns
///
/// A layout job ready to be laid out into a galley.
#[must_use]
pub fn layout_job(
    text: &str,
    theme: &MarkupTheme,
    reveal: Option<Range<usize>>,
    wrap_width: f32,
) -> LayoutJob {
    let mut job = LayoutJob {
        text: text.to_owned(),
        ..LayoutJob::default()
    };
    job.wrap.max_width = wrap_width;

    let mut tokens = LineTokens::default();
    let mut line_start = 0;
    for line in text.split('\n') {
        let line_end = line_start + line.len();
        let revealed = reveal
            .as_ref()
            .is_some_and(|range| range.start <= line_end && line_start <= range.end);

        let heading = parse_heading(line);
        let size = theme.font_size * heading.map_or(1.0, |(level, _)| HEADING_SCALE[level - 1]);
        let mut styles = StyleSet::default();
        let content_start = if let Some((_, marker_len)) = heading {
            styles = styles.toggled(InlineStyle::Bold);
            push_section(
                &mut job,
                line_start..line_start + marker_len,
                theme.marker_format(size, revealed),
            );
            marker_len
        } else if let Some(prefix) = parse_list_prefix(line) {
            push_section(
                &mut job,
                line_start..line_start + prefix.content_start(),
                theme.list_format(size),
            );
            if prefix.kind == ListKind::Task(true) {
                // Checked items read as done: their text is struck through.
                styles = styles.toggled(InlineStyle::Strikethrough);
            }
            prefix.content_start()
        } else {
            0
        };

        let content = &line[content_start..];
        let content_offset = line_start + content_start;
        tokens.scan(content);
        let line_text = LineText {
            theme,
            size,
            offset: content_offset,
            links: &tokens.links,
        };
        let mut position = 0;
        for &marker in &tokens.markers {
            line_text.push(&mut job, position..marker.start, styles);
            push_section(
                &mut job,
                content_offset + marker.start..content_offset + marker.end(),
                theme.marker_format(size, revealed),
            );
            styles = styles.toggled(marker.style);
            position = marker.end();
        }
        line_text.push(&mut job, position..content.len(), styles);

        if line_end < text.len() {
            push_section(
                &mut job,
                line_end..line_end + 1,
                theme.text_format(size, StyleSet::default()),
            );
        }
        line_start = line_end + 1;
    }

    if job.sections.is_empty() {
        // An empty note still needs a format so the cursor gets the right height.
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            byte_range: ByteIndex(0)..ByteIndex(0),
            format: theme.text_format(theme.font_size, StyleSet::default()),
        });
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> MarkupTheme {
        MarkupTheme {
            font_size: 14.0,
            text_color: Color32::WHITE,
            strong_color: Color32::YELLOW,
            marker_color: Color32::GRAY,
            accent_color: Color32::BLUE,
            code_background: Color32::DARK_GRAY,
            bold_family: None,
        }
    }

    fn styles_of(line: &str) -> Vec<(InlineStyle, usize)> {
        let mut tokens = LineTokens::default();
        tokens.scan(line);
        tokens
            .markers
            .iter()
            .map(|marker| (marker.style, marker.start))
            .collect()
    }

    fn links_of(line: &str) -> Vec<Range<usize>> {
        let mut tokens = LineTokens::default();
        tokens.scan(line);
        tokens.links
    }

    #[test]
    fn finds_links_and_trims_sentence_punctuation() {
        assert_eq!(links_of("go to https://a.io/x."), vec![6..20]);
        assert_eq!(
            links_of("(http://a.io) and https://b.io"),
            vec![1..12, 18..30]
        );
        assert_eq!(links_of("https:// alone"), vec![]);
        assert_eq!(links_of("xhttps://a.io"), vec![]);
    }

    #[test]
    fn markers_inside_links_are_ignored() {
        assert_eq!(styles_of("https://a.io/__init__*x*"), vec![]);
        assert_eq!(
            styles_of("**https://a.io** b"),
            vec![(InlineStyle::Bold, 0), (InlineStyle::Bold, 14)]
        );
    }

    #[test]
    fn link_at_finds_links_on_any_line_after_prefixes() {
        let text = "intro\n\u{2022} see https://a.io/x now";
        let start = text.find("https").expect("link");
        let link = start..start + "https://a.io/x".len();
        assert_eq!(link_at(text, start), Some(link.clone()));
        assert_eq!(link_at(text, link.end), Some(link));
        assert_eq!(link_at(text, 2), None);
        assert_eq!(link_at(text, text.len()), None);
    }

    #[test]
    fn layout_styles_links() {
        let text = "a https://a.io b";
        let job = layout_job(text, &theme(), None, 200.0);
        assert_eq!(format_at(&job, 5).color, Color32::BLUE);
        assert_ne!(format_at(&job, 5).underline, Stroke::NONE);
        assert_eq!(format_at(&job, 0).color, Color32::WHITE);
        assert_eq!(format_at(&job, 15).color, Color32::WHITE);
    }

    /// Return the section covering `byte` in a laid-out job.
    fn format_at(job: &LayoutJob, byte: usize) -> &TextFormat {
        &job.sections
            .iter()
            .find(|section| section.byte_range.contains(&ByteIndex(byte)))
            .expect("every byte must be covered by a section")
            .format
    }

    #[test]
    fn parses_bullet_prefix() {
        let prefix = parse_list_prefix("  \u{2022} item").expect("bullet line");
        assert_eq!(prefix.indent, 2);
        assert_eq!(prefix.kind, ListKind::Bullet);
        assert_eq!(prefix.content_start(), 2 + BULLET_MARKER.len());
    }

    #[test]
    fn parses_numbered_prefix() {
        let prefix = parse_list_prefix("12. item").expect("numbered line");
        assert_eq!(prefix.kind, ListKind::Numbered(12));
        assert_eq!(prefix.marker_len, 4);
    }

    #[test]
    fn parses_task_prefixes() {
        let open = parse_list_prefix("  [ ] milk").expect("task line");
        assert_eq!(open.kind, ListKind::Task(false));
        assert_eq!(open.content_start(), 6);
        for done in ["[x] milk", "[X] milk"] {
            let prefix = parse_list_prefix(done).expect("task line");
            assert_eq!(prefix.kind, ListKind::Task(true));
        }
        assert_eq!(parse_list_prefix("[] milk"), None);
        assert_eq!(parse_list_prefix("[ ]milk"), None);
        assert_eq!(parse_task_marker("[ ]"), None);
    }

    #[test]
    fn layout_strikes_through_checked_tasks_only() {
        let text = "[x] done\n[ ] open";
        let job = layout_job(text, &theme(), None, 200.0);
        assert_ne!(format_at(&job, 5).strikethrough, Stroke::NONE);
        assert_eq!(format_at(&job, 14).strikethrough, Stroke::NONE);
        assert_eq!(format_at(&job, 0).color, Color32::BLUE);
    }

    #[test]
    fn rejects_non_list_lines() {
        assert_eq!(parse_list_prefix("1.5 apples"), None);
        assert_eq!(parse_list_prefix("plain"), None);
        assert_eq!(parse_list_prefix("1."), None);
        assert_eq!(parse_list_prefix("1234567890. too long"), None);
    }

    #[test]
    fn parses_headings() {
        assert_eq!(parse_heading("# Title"), Some((1, 2)));
        assert_eq!(parse_heading("### Small"), Some((3, 4)));
        assert_eq!(parse_heading("#### Too deep"), None);
        assert_eq!(parse_heading("#tag"), None);
    }

    #[test]
    fn prefix_len_covers_headings_and_lists() {
        assert_eq!(line_prefix_len("## Hi"), 3);
        assert_eq!(line_prefix_len("1. x"), 3);
        assert_eq!(line_prefix_len("text"), 0);
    }

    #[test]
    fn finds_paired_markers() {
        assert_eq!(
            styles_of("a **b** *c*"),
            vec![
                (InlineStyle::Bold, 2),
                (InlineStyle::Bold, 5),
                (InlineStyle::Italic, 8),
                (InlineStyle::Italic, 10),
            ]
        );
    }

    #[test]
    fn drops_unpaired_marker() {
        assert_eq!(styles_of("**open only"), vec![]);
        assert_eq!(
            styles_of("*a* *b"),
            vec![(InlineStyle::Italic, 0), (InlineStyle::Italic, 2)]
        );
    }

    #[test]
    fn ignores_isolated_markers() {
        assert_eq!(styles_of("2 * 3 * 4"), vec![]);
    }

    #[test]
    fn ignores_markers_inside_code() {
        assert_eq!(
            styles_of("`a**b**`"),
            vec![(InlineStyle::Code, 0), (InlineStyle::Code, 7)]
        );
    }

    #[test]
    fn handles_multibyte_text_around_markers() {
        assert_eq!(
            styles_of("\u{e9}**\u{fc}**"),
            vec![(InlineStyle::Bold, 2), (InlineStyle::Bold, 6)]
        );
    }

    #[test]
    fn layout_covers_every_byte() {
        let text = "# Head\n\u{2022} **bold** ~~gone~~\n2. `code`\n";
        let job = layout_job(text, &theme(), None, 200.0);
        let mut expected_start = 0;
        for section in &job.sections {
            assert_eq!(section.byte_range.start.0, expected_start);
            expected_start = section.byte_range.end.0;
        }
        assert_eq!(expected_start, text.len());
    }

    #[test]
    fn layout_applies_inline_styles() {
        let text = "**b** *i* __u__ ~~s~~";
        let job = layout_job(text, &theme(), None, 200.0);
        assert_eq!(format_at(&job, 2).color, Color32::YELLOW);
        assert!(format_at(&job, 7).italics);
        assert_ne!(format_at(&job, 12).underline, Stroke::NONE);
        assert_ne!(format_at(&job, 18).strikethrough, Stroke::NONE);
    }

    #[test]
    fn layout_hides_markers_unless_revealed() {
        let text = "**b**";
        let hidden = layout_job(text, &theme(), None, 200.0);
        assert_eq!(format_at(&hidden, 0).color, Color32::TRANSPARENT);
        let revealed = layout_job(text, &theme(), Some(0..0), 200.0);
        assert_eq!(format_at(&revealed, 0).color, Color32::GRAY);
    }

    #[test]
    fn layout_colors_list_markers() {
        let job = layout_job("1. a", &theme(), None, 200.0);
        assert_eq!(format_at(&job, 0).color, Color32::BLUE);
    }

    #[test]
    fn layout_of_empty_text_has_a_section() {
        let job = layout_job("", &theme(), None, 200.0);
        assert_eq!(job.sections.len(), 1);
    }
}
