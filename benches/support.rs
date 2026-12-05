//! Shared by the benchmarks (`benches/core.rs`) and the performance budgets
//! (`tests/budgets.rs`), which include this file as a module of their own.

use std::hint::black_box;

use eframe::egui::{Context, Event, Id, Pos2, RawInput, Rect, Vec2};
use tack::editor;
use tack::markup::MarkupTheme;
use tack::note::NoteStore;
use tack::theme::{self, AppTheme};

/// One block of realistic note markup: headings, both list kinds, nesting and every style.
const BLOCK: &str = "# Groceries for the week\n\
\u{2022} **milk** and *eggs*\n\
\u{2022} __bread__, ~~butter~~ and `jam`\n    \u{2022} nested item\n\
1. first step\n2. second step\n    1. nested step\n\
Plain paragraph text with 2 * 3 math and a caf\u{e9}.\n\n";

/// Note text of at least `size` bytes made of whole [`BLOCK`]s.
pub fn note_text(size: usize) -> String {
    BLOCK.repeat(size.div_ceil(BLOCK.len()))
}

/// A store holding one note with `text`, as the notes file of someone with one big note.
pub fn store_with_note(text: &str) -> NoteStore {
    let mut store = NoteStore::default();
    let id = store.create_note();
    if let Some(note) = store.get_mut(id) {
        note.text = text.to_owned();
    }
    store
}

/// A note window without the window: an egui context drawing Tack's note editor, with the
/// fonts, theme and size of the real one, but no GPU.
pub struct NoteWindow {
    ctx: Context,
    text: String,
    markup: MarkupTheme,
    editor: Id,
}

impl NoteWindow {
    /// Inner size of a new note window, in points (`DEFAULT_NOTE_SIZE` in the app).
    const SIZE: Vec2 = Vec2::splat(300.0);

    /// A window showing `text` with the caret in the editor, after its first frames.
    pub fn new(text: &str) -> Self {
        let ctx = Context::default();
        let bold = theme::install_fonts(&ctx);
        let mut window = Self {
            markup: AppTheme::Dark.markup_theme(bold),
            ctx,
            text: text.to_owned(),
            editor: Id::unique("note_editor"),
        };
        window
            .ctx
            .memory_mut(|memory| memory.request_focus(window.editor));
        // The first frame loads the fonts and lays out the note; the second settles focus.
        window.frame(Vec::new());
        window.frame(Vec::new());
        window
    }

    /// Type one character and draw the frame it causes: the editor's styling, egui's layout
    /// of the whole note and the tessellation into triangles. This is all the CPU work
    /// between a key press and the GPU drawing it.
    ///
    /// # Returns
    ///
    /// The length of the note afterwards, to check that the character arrived.
    pub fn type_char(&mut self) -> usize {
        self.frame(vec![Event::Text(String::from("x"))]);
        self.text.len()
    }

    /// Run one frame with `events` and tessellate its output.
    fn frame(&mut self, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Self::SIZE)),
            events,
            ..RawInput::default()
        };
        // Borrow the fields one by one: the closure uses some while `run_ui` uses `ctx`.
        let Self {
            ctx,
            text,
            markup,
            editor,
        } = self;
        let mut output = ctx.run_ui(input, |ui| {
            editor::show(ui, *editor, text, markup, None);
        });
        // New glyphs for the font atlas, which a real window uploads to the GPU. There is no GPU
        // here, and debug builds of egui panic if they are dropped without saying so.
        output.textures_delta.clear();
        black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
    }
}
