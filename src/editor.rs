//! The rich-text note editor widget: an egui `TextEdit` with live markup styling, formatting
//! shortcuts and smart list handling.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{
    self, CursorIcon, Event, Frame, Id, Key, KeyboardShortcut, Modifiers, OpenUrl, Response,
    RichText, TextBuffer, Ui,
    text::{ByteIndex, CCursor, CCursorRange, Galley},
    text_edit::TextEditState,
    text_selection::text_cursor_state::{byte_index_from_char_index, char_index_from_byte_index},
};

use crate::editing::{self, ListStyle, Selection};
use crate::markup::{self, InlineStyle, MarkupTheme};

/// A formatting command that can be triggered from the toolbar or a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    /// Toggle an inline style on the selection.
    Inline(InlineStyle),
    /// Toggle a list style on the selected lines.
    List(ListStyle),
}

/// `Ctrl` (or `Cmd` on macOS) plus `Shift`.
const COMMAND_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::COMMAND
};

/// Toolbar/shortcut definition for one command.
pub struct CommandSpec {
    /// The command to run.
    pub command: EditCommand,
    /// Keyboard shortcut triggering it.
    pub shortcut: KeyboardShortcut,
    /// Tooltip text (the shortcut is appended automatically).
    pub description: &'static str,
}

/// All formatting commands in toolbar order.
pub const COMMANDS: [CommandSpec; 8] = [
    CommandSpec {
        command: EditCommand::Inline(InlineStyle::Bold),
        shortcut: KeyboardShortcut::new(Modifiers::COMMAND, Key::B),
        description: "Bold",
    },
    CommandSpec {
        command: EditCommand::Inline(InlineStyle::Italic),
        shortcut: KeyboardShortcut::new(Modifiers::COMMAND, Key::I),
        description: "Italic",
    },
    CommandSpec {
        command: EditCommand::Inline(InlineStyle::Underline),
        shortcut: KeyboardShortcut::new(Modifiers::COMMAND, Key::U),
        description: "Underline",
    },
    CommandSpec {
        command: EditCommand::Inline(InlineStyle::Strikethrough),
        shortcut: KeyboardShortcut::new(COMMAND_SHIFT, Key::X),
        description: "Strikethrough",
    },
    CommandSpec {
        command: EditCommand::Inline(InlineStyle::Code),
        shortcut: KeyboardShortcut::new(Modifiers::COMMAND, Key::E),
        description: "Inline code",
    },
    CommandSpec {
        command: EditCommand::List(ListStyle::Bulleted),
        shortcut: KeyboardShortcut::new(COMMAND_SHIFT, Key::L),
        description: "Bulleted list",
    },
    CommandSpec {
        command: EditCommand::List(ListStyle::Numbered),
        shortcut: KeyboardShortcut::new(COMMAND_SHIFT, Key::O),
        description: "Numbered list",
    },
    CommandSpec {
        command: EditCommand::List(ListStyle::Checklist),
        shortcut: KeyboardShortcut::new(COMMAND_SHIFT, Key::C),
        description: "Checklist",
    },
];

impl EditCommand {
    /// Label for the toolbar button, styled to preview its effect.
    #[must_use]
    pub fn button_text(self) -> RichText {
        match self {
            Self::Inline(InlineStyle::Bold) => RichText::new("B").strong(),
            Self::Inline(InlineStyle::Italic) => RichText::new("I").italics(),
            Self::Inline(InlineStyle::Underline) => RichText::new("U").underline(),
            Self::Inline(InlineStyle::Strikethrough) => RichText::new("S").strikethrough(),
            Self::Inline(InlineStyle::Code) => RichText::new("</>").monospace(),
            Self::List(ListStyle::Bulleted) => RichText::new("\u{2022}"),
            Self::List(ListStyle::Numbered) => RichText::new("1."),
            Self::List(ListStyle::Checklist) => RichText::new("[ ]").monospace(),
        }
    }
}

/// Convert an egui character range into a byte [`Selection`].
fn to_selection(text: &str, range: CCursorRange) -> Selection {
    let byte = |cursor: CCursor| byte_index_from_char_index(text, cursor.index).0;
    Selection::new(byte(range.primary), byte(range.secondary))
}

/// Convert a byte [`Selection`] into an egui character range.
fn to_char_range(text: &str, selection: Selection) -> CCursorRange {
    let cursor = |byte: usize| CCursor::new(char_index_from_byte_index(text, ByteIndex(byte)));
    CCursorRange::two(cursor(selection.start), cursor(selection.end))
}

/// [`COMMANDS`] ordered for shortcut matching: Shift variants first, because egui ignores
/// extra Shift when matching (Ctrl+Shift+X would otherwise also match a Ctrl+X shortcut).
fn shortcut_match_order() -> impl Iterator<Item = &'static CommandSpec> {
    let with_shift = |spec: &&CommandSpec| spec.shortcut.modifiers.shift;
    COMMANDS
        .iter()
        .filter(with_shift)
        .chain(COMMANDS.iter().filter(move |spec| !with_shift(spec)))
}

/// Consume the first pressed formatting shortcut, if any.
fn take_shortcut(ui: &Ui) -> Option<EditCommand> {
    ui.input_mut(|input| {
        shortcut_match_order()
            .find(|spec| input.consume_shortcut(&spec.shortcut))
            .map(|spec| spec.command)
    })
}

/// A list key the editor handles itself: Enter (continue the list) or Tab/Shift+Tab (indent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListKey {
    Enter,
    Tab { outdent: bool },
}

impl ListKey {
    /// The list key `event` presses, if any. Enter with a modifier (Shift+Enter) is a plain new
    /// line, so it is not one.
    fn of(event: &Event) -> Option<Self> {
        match event {
            Event::Key {
                key: Key::Enter,
                pressed: true,
                modifiers,
                ..
            } if modifiers.is_none() => Some(Self::Enter),
            Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } => Some(Self::Tab {
                outdent: modifiers.shift,
            }),
            _ => None,
        }
    }

    /// Apply the key to `text`; `None` when it does not apply there (not in a list).
    fn apply(self, text: &mut String, selection: Selection) -> Option<Selection> {
        match self {
            Self::Enter => editing::continue_list(text, selection),
            Self::Tab { outdent } => editing::indent_lines(text, selection, outdent),
        }
    }
}

/// Whether the `TextEdit` handles `event` by changing the text or moving the caret.
fn is_keyboard_edit(event: &Event) -> bool {
    match event {
        Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_) => true,
        Event::Key { pressed, .. } => *pressed,
        _ => false,
    }
}

/// Where keyboard events wait for the next frame of the editor `id`.
fn deferred_events_id(id: Id) -> Id {
    id.with("deferred keyboard events")
}

/// Put the keyboard events deferred by the last frame back in front of this frame's events.
fn restore_deferred_events(ui: &Ui, id: Id) {
    // `remove_temp` takes the stored value out (Python: `dict.pop(key, None)`).
    let Some(deferred) = ui.data_mut(|data| data.remove_temp::<Vec<Event>>(deferred_events_id(id)))
    else {
        return;
    };
    ui.input_mut(|input| {
        // Like Python's `input.events = deferred + input.events`; `append` moves the events
        // over without copying them.
        let mut events = deferred;
        events.append(&mut input.events);
        input.events = events;
    });
}

/// Handle Enter (list continuation) and Tab/Shift+Tab (list indentation) before the `TextEdit`
/// sees them, in the order they were typed.
///
/// Several keys can arrive in one frame (fast typing or pasted input). The list keys at the
/// front of the frame's events are applied here, one after another. Once an event the
/// `TextEdit` must handle comes first (typed text, or a list key outside a list), a later list
/// key would act on text the `TextEdit` has not changed yet, so it and the keyboard events after
/// it wait for the next frame. Keys are only consumed when a list operation actually applies.
///
/// # Arguments
///
/// * `ui` - The editor's `Ui`
/// * `id` - The editor's id
/// * `text` - Note text
/// * `selection` - Selection before this frame's keys
///
/// # Returns
///
/// The selection after the list keys applied this frame, or `None` if none applied.
fn handle_list_keys(ui: &Ui, id: Id, text: &mut String, selection: Selection) -> Option<Selection> {
    let mut deferred = Vec::new();
    let edited = ui.input_mut(|input| {
        let events = &mut input.events;
        let mut edited = None;
        let mut index = 0;
        while index < events.len() {
            let key = ListKey::of(&events[index]);
            let applied = key.and_then(|key| key.apply(text, edited.unwrap_or(selection)));
            if let Some(new_selection) = applied {
                // The next key continues from the renumbered list, as it would a frame later.
                edited =
                    Some(editing::normalize_lists(text, new_selection).unwrap_or(new_selection));
                events.remove(index);
            } else if is_keyboard_edit(&events[index]) {
                break;
            } else {
                index += 1;
            }
        }
        // `index` is now the first event left to the `TextEdit`; defer from the next list key.
        let next_key = events
            .iter()
            .skip(index + 1)
            .position(|event| ListKey::of(event).is_some())
            .map(|offset| index + 1 + offset);
        if let Some(start) = next_key {
            // Pointer events were already applied to this frame's pointer state, so they stay.
            let (keyboard, other): (Vec<Event>, Vec<Event>) =
                events.drain(start..).partition(is_keyboard_edit);
            events.extend(other);
            deferred = keyboard;
        }
        edited
    });
    if !deferred.is_empty() {
        ui.data_mut(|data| data.insert_temp(deferred_events_id(id), deferred));
        ui.ctx().request_repaint();
    }
    edited
}

/// Apply a command to `text`.
fn apply_command(text: &mut String, selection: Selection, command: EditCommand) -> Selection {
    match command {
        EditCommand::Inline(style) => editing::toggle_inline(text, selection, style),
        EditCommand::List(style) => editing::toggle_list(text, selection, style),
    }
}

/// Store `selection` (after list normalization) as the editor's cursor.
fn commit(ui: &Ui, id: Id, state: &mut TextEditState, text: &mut String, selection: Selection) {
    let selection = editing::normalize_lists(text, selection).unwrap_or(selection);
    state
        .cursor
        .set_char_range(Some(to_char_range(text, selection)));
    // `store` takes ownership, so hand egui a cheap clone (the undo history is behind an `Arc`).
    state.clone().store(ui.ctx(), id);
}

/// Make links in the editor clickable: Ctrl+click opens the link under the mouse pointer.
///
/// A plain click still places the caret, so link text stays easy to edit.
///
/// # Arguments
///
/// * `ui` - The editor's `Ui`
/// * `text` - Note text, as laid out in `galley`
/// * `galley` - The laid-out text from this frame
/// * `galley_pos` - Where `galley` was drawn on screen
/// * `response` - The editor's response
///
/// # Returns
///
/// `response`, with a hint on how to open a link while one is hovered.
fn handle_links(
    ui: &Ui,
    text: &str,
    galley: &Galley,
    galley_pos: egui::Pos2,
    response: Response,
) -> Response {
    let hovered_link = response.hover_pos().and_then(|pointer| {
        let cursor = galley.cursor_from_pos(pointer - galley_pos);
        markup::link_at(text, byte_index_from_char_index(text, cursor.index).0)
    });
    let Some(link) = hovered_link else {
        return response;
    };
    if ui.input(|input| input.modifiers.command) {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        if response.clicked() {
            ui.ctx().open_url(OpenUrl::new_tab(&text[link]));
        }
    }
    response.on_hover_text("Ctrl+click to open the link")
}

/// Show the note editor filling the available space.
///
/// # Arguments
///
/// * `ui` - Where to draw
/// * `id` - Stable widget id of this editor (keeps cursor and undo state between frames)
/// * `text` - Note text, edited in place
/// * `theme` - Markup fonts and colors
/// * `command` - A toolbar command to apply this frame, if any
///
/// # Returns
///
/// `true` if the text changed.
pub fn show(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    theme: &MarkupTheme,
    command: Option<EditCommand>,
) -> bool {
    let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
    let focused = ui.memory(|memory| memory.has_focus(id));
    let mut selection = state
        .cursor
        .char_range()
        .map_or(Selection::caret(text.len()), |range| {
            to_selection(text, range)
        });

    restore_deferred_events(ui, id);
    let command = command.or_else(|| focused.then(|| take_shortcut(ui)).flatten());
    let commanded = command.map(|command| apply_command(text, selection, command));
    let edited = focused
        .then(|| handle_list_keys(ui, id, text, commanded.unwrap_or(selection)))
        .flatten()
        .or(commanded);
    let mut changed = false;
    if let Some(new_selection) = edited {
        commit(ui, id, &mut state, text, new_selection);
        selection = new_selection;
        changed = true;
    }
    if command.is_some() {
        ui.memory_mut(|memory| memory.request_focus(id));
    }

    // Markers are revealed on the lines containing the selection while the editor has focus.
    let reveal: Option<Range<usize>> =
        (focused || command.is_some()).then(|| editing::touched_line_span(text, selection));
    let mut layouter = |ui: &Ui, buffer: &dyn TextBuffer, wrap_width: f32| -> Arc<Galley> {
        let job = markup::layout_job(buffer.as_str(), theme, reveal.clone(), wrap_width);
        // egui caches galleys by job hash, so unchanged notes are not laid out again.
        ui.painter().layout_job(job)
    };

    let output = egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::TextEdit::multiline(text)
                .id(id)
                .frame(Frame::NONE)
                .desired_width(f32::INFINITY)
                .min_size(ui.available_size())
                .lock_focus(true)
                .layouter(&mut layouter)
                .show(ui)
        })
        .inner;

    // The editor has no visible label, so name it for screen readers. `accessible_name` takes
    // the response by value and hands it back, which moves it out of `output`; the other fields
    // of `output` stay usable on their own.
    let response = output.response.response.accessible_name("Note text");
    let response = handle_links(ui, text, &output.galley, output.galley_pos, response);
    let Some(range) = output.cursor_range else {
        return changed;
    };
    let mut selection = to_selection(text, range);
    // A click on a checklist box checks or unchecks it. The marker keeps its length, so the
    // caret egui just placed stays valid.
    if response.clicked() && selection.is_empty() && editing::toggle_task_at(text, selection.start)
    {
        changed = true;
        // This frame was drawn before the toggle; draw the new box state right away.
        ui.ctx().request_repaint();
    }
    if response.changed() {
        changed = true;
        if let Some(normalized) = editing::normalize_lists(text, selection) {
            let mut state = output.state;
            commit(ui, id, &mut state, text, normalized);
            selection = normalized;
        }
    }
    // The galley was laid out with last frame's cursor line; repaint once if it moved so the
    // markers on the new line are revealed immediately.
    let now_focused = response.has_focus();
    let new_reveal = now_focused.then(|| editing::touched_line_span(text, selection));
    if new_reveal != reveal {
        ui.ctx().request_repaint();
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::text::CharIndex;

    #[test]
    fn selection_round_trips_through_char_range() {
        let text = "\u{e9}a\u{2022}b";
        let selection = Selection::new(2, 6);
        assert_eq!(
            to_selection(text, to_char_range(text, selection)),
            selection
        );
    }

    #[test]
    fn char_range_uses_character_indices() {
        let text = "\u{e9}\u{e9}x";
        let range = to_char_range(text, Selection::new(2, 4));
        assert_eq!(range.as_sorted_char_range(), CharIndex(1)..CharIndex(2));
    }

    #[test]
    fn shortcut_order_covers_all_commands_shift_first() {
        let order: Vec<&CommandSpec> = shortcut_match_order().collect();
        assert_eq!(order.len(), COMMANDS.len());
        let first_plain = order
            .iter()
            .position(|spec| !spec.shortcut.modifiers.shift)
            .expect("plain shortcuts exist");
        assert!(
            order[first_plain..]
                .iter()
                .all(|spec| !spec.shortcut.modifiers.shift)
        );
    }

    #[test]
    fn apply_command_dispatches() {
        let mut text = String::from("x");
        apply_command(
            &mut text,
            Selection::new(0, 1),
            EditCommand::Inline(InlineStyle::Bold),
        );
        assert_eq!(text, "**x**");
        apply_command(
            &mut text,
            Selection::caret(0),
            EditCommand::List(ListStyle::Bulleted),
        );
        assert_eq!(text, "\u{2022} **x**");
    }

    mod gui {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable as _;

        use super::*;
        use crate::theme::AppTheme;

        /// A key press, as the keyboard sends it.
        fn press(key: Key, modifiers: Modifiers) -> Event {
            Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }
        }

        /// List items typed with every list key: Enter continues the list, Tab indents, Shift+Tab
        /// outdents, and Enter on an empty item ends the list.
        fn typing() -> Vec<Event> {
            let text = |text: &str| Event::Text(text.to_owned());
            vec![
                text("- a"),
                press(Key::Enter, Modifiers::NONE),
                text("b"),
                press(Key::Enter, Modifiers::NONE),
                press(Key::Tab, Modifiers::NONE),
                text("c"),
                press(Key::Enter, Modifiers::NONE),
                press(Key::Tab, Modifiers::SHIFT),
                text("d"),
                press(Key::Enter, Modifiers::NONE),
                press(Key::Enter, Modifiers::NONE),
                text("e"),
            ]
        }

        /// The note text after typing `frames` into a focused editor, one frame each.
        fn typed(frames: Vec<Vec<Event>>) -> String {
            let theme = AppTheme::Dark.markup_theme(None);
            let id = Id::unique("editor");
            let mut harness = Harness::new_ui_state(
                move |ui, text: &mut String| {
                    show(ui, id, text, &theme, None);
                },
                String::new(),
            );
            harness
                .get_by_role(egui::accesskit::Role::MultilineTextInput)
                .focus();
            harness.run();
            for events in frames {
                harness.input_mut().events.extend(events);
                harness.step();
            }
            // Each frame handles the keys up to the next list key that had to wait; one frame per
            // event is always enough.
            harness.run_steps(typing().len());
            harness.state().clone()
        }

        #[test]
        fn list_keys_typed_in_one_frame_act_as_if_typed_one_by_one() {
            let one_by_one = typed(typing().into_iter().map(|event| vec![event]).collect());
            assert_eq!(
                one_by_one,
                "\u{2022} a\n\u{2022} b\n    \u{2022} c\n\u{2022} d\ne"
            );
            assert_eq!(typed(vec![typing()]), one_by_one);
        }
    }
}
