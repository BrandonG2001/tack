//! The application: a small manager window plus one native window per open note.
//!
//! Each note is an egui *deferred* viewport, so every note window repaints independently and
//! only when it receives input. Typing in one note never redraws the others. State is shared
//! between windows through an `Arc<RwLock<..>>` because deferred viewport callbacks must be
//! `Send + Sync + 'static`.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, OnceLock, PoisonError, RwLock, RwLockWriteGuard};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Button, Color32, Context, DroppedFileHandle, FontFamily, Frame, IconData, Id, Key,
    KeyboardShortcut, Layout, Margin, Modifiers, Pos2, Response, RichText, Sense, Stroke, TextEdit,
    Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel,
};

use crate::autostart::{self, Autostart};
use crate::backup::{self, Backup};
use crate::editor::{self, COMMANDS, EditCommand};
use crate::error_log::{ErrorLog, LOG_FILE_NAME};
use crate::export;
use crate::import;
use crate::markup::MarkupTheme;
use crate::note::{
    ListedNote, Note, NoteColor, NoteId, NoteSort, NoteStore, TRASH_DAYS, Timestamp, WindowRect,
};
use crate::saver::Saver;
use crate::storage::{self, PORTABLE_DIR};
use crate::theme::{self, AppTheme};
use crate::tray::{Tray, TrayAction};
use crate::update::{CHECK_INTERVAL, GitHub, Release, ReleaseSource, UpdateChecker, Version};

/// Application name shown in window titles.
pub const APP_NAME: &str = "Tack";

/// Application id used for window grouping on Linux desktops.
pub const APP_ID: &str = "tack";

/// Window icon, decoded once on first use.
///
/// `LazyLock` is like a module-level value computed on first access (similar to a cached
/// function in Python). Every window shares the same `Arc`, so egui sees an unchanged icon on
/// each frame and never re-sends it to the OS.
static ICON: LazyLock<Arc<IconData>> = LazyLock::new(|| {
    Arc::new(
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
            .expect("the bundled icon is a valid PNG"),
    )
});

/// Offset between windows lined up by "Gather", in points.
const GATHER_STEP: Vec2 = Vec2::splat(28.0);

/// Delay between the first unsaved change and writing to disk.
const SAVE_DELAY: Duration = Duration::from_millis(600);

/// Allowed UI zoom factors.
const ZOOM_RANGE: RangeInclusive<f32> = 0.5..=3.0;

/// Shortcut creating a new note from any window.
const NEW_NOTE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);

/// Inner size of a newly created note window.
const DEFAULT_NOTE_SIZE: [f32; 2] = [300.0, 300.0];

/// Smallest allowed note window.
const MIN_NOTE_SIZE: [f32; 2] = [280.0, 140.0];

/// Text color on a note toolbar: dark on the pastel colors, light on the dark ones, whatever
/// the theme.
const fn toolbar_text(color: NoteColor) -> Color32 {
    if color.is_dark() {
        Color32::from_gray(235)
    } else {
        Color32::from_gray(25)
    }
}

/// Hover and pressed highlight on a note toolbar, `alpha` strong: darkening on the pastel
/// colors, lightening on the dark ones.
fn toolbar_highlight(color: NoteColor, alpha: u8) -> Color32 {
    if color.is_dark() {
        Color32::from_white_alpha(alpha)
    } else {
        Color32::from_black_alpha(alpha)
    }
}

/// How strongly the note accent tints the note body.
const BODY_TINT: f32 = 0.08;

/// What the user did in the list window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListAction {
    /// Open the note, or bring its window to the front.
    Open(NoteId),
    /// Star the note (list it first), or unstar it.
    ToggleStar(NoteId),
    /// Move the note to the trash.
    Trash(NoteId),
    /// Take the note just trashed back out of the trash.
    Undo,
    /// Take a note out of the trash, closed.
    Restore(NoteId),
    /// Delete a trashed note for good: the first click asks for confirmation.
    Delete(NoteId),
    /// Delete every trashed note for good: the first click asks for confirmation.
    EmptyTrash,
    /// Replace every note with the daily backup at this index: the first click asks for
    /// confirmation.
    RestoreBackup(usize),
    /// Switch the list window to another view.
    Show(ListView),
}

/// What the list window shows below its top row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ListView {
    /// The notes, with search and sort.
    #[default]
    Notes,
    /// Deleted notes and the daily backups.
    Trash,
    /// About Tack, its settings and the keyboard shortcuts.
    Settings,
}

/// A delete for good that is waiting for its confirming second click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    /// Delete one note.
    Delete(NoteId),
    /// Empty the trash.
    EmptyTrash,
    /// Restore the backup at this index.
    RestoreBackup(usize),
}

/// The note most recently moved to the trash, for Undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrashedNote {
    id: NoteId,
    /// Whether its window was open, so Undo can reopen it.
    was_open: bool,
}

/// Where the list window is, as far as minimizing it to the tray goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ListWindow {
    /// On screen (or minimized while there is no tray).
    #[default]
    Shown,
    /// Minimized, then hidden so it waits in the tray instead of the taskbar.
    InTray,
    /// Being brought back from the tray. Some window systems still report it minimized for a
    /// frame or two, which must not send it straight back.
    Restoring,
}

/// A message shown at the top of the manager window.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    /// The outcome of something the user did, e.g. an export.
    Info(String),
    /// Something went wrong, e.g. the notes could not be saved.
    Error(String),
}

/// State shared by the manager window and every note window.
struct AppState {
    store: NoteStore,
    /// Writes notes to disk on a background thread.
    saver: Saver,
    /// When the oldest unsaved change happened.
    dirty_since: Option<Instant>,
    /// Message shown at the top of the manager window. Set it with [`AppState::set_status`],
    /// which also logs errors.
    status: Option<Status>,
    /// Where errors are recorded.
    log: ErrorLog,
    bold_family: Option<FontFamily>,
    markup: MarkupTheme,
    /// Placement each open window was created with. Kept fixed while the window is open so
    /// egui never fights the user by re-sending stale positions.
    spawn_rects: HashMap<NoteId, Option<WindowRect>>,
    /// Delete for good awaiting its second click.
    confirming: Option<Confirm>,
    /// The note most recently trashed, offered for Undo until it leaves the trash.
    undo: Option<TrashedNote>,
    /// What the list window shows.
    view: ListView,
    /// Whether the notes live in a `tack_data` folder next to the program.
    portable: bool,
    /// The note whose list row takes the keyboard focus in the next frame, if still listed.
    focus_note: Option<NoteId>,
    /// The notes file, whose backups the trash view offers to restore.
    data_path: PathBuf,
    /// Daily backups, newest first, read when the trash view opens.
    backups: Vec<Backup>,
    /// Index into `backups` of the one picked for restoring.
    selected_backup: usize,
    /// Folder in which Markdown exports are created.
    export_parent: PathBuf,
    /// Text typed into the manager search box.
    search: String,
    /// Set by the tray's Quit, so closing the list window exits instead of hiding it.
    quitting: bool,
    /// The user's startup entry, if this system has a place for one.
    autostart: Option<Autostart>,
    /// Whether the startup entry exists, read once at startup instead of every frame.
    starts_with_computer: bool,
    /// Whether the windows were hidden from the tray (or at startup).
    windows_hidden: bool,
    /// Whether the list window was minimized to the tray.
    list_window: ListWindow,
    /// Makes the source the update check asks: GitHub, or a stand-in in tests.
    release_source: fn() -> Box<dyn ReleaseSource>,
    /// Checks for updates in the background while the setting is on.
    update_checker: Option<UpdateChecker>,
    /// A newer release found by the update check.
    available_update: Option<Release>,
}

/// The eframe application.
pub struct TackApp {
    state: Arc<RwLock<AppState>>,
    /// The system tray icon, if the desktop has a tray.
    tray: Option<Tray>,
    /// Hide every window on the first frame: started with `--hidden` and a tray exists.
    hide_on_start: bool,
}

/// Lock shared state for writing.
///
/// A poisoned lock only means another window panicked mid-frame; the data is still valid plain
/// text, so recover it instead of crashing every window.
fn lock(state: &RwLock<AppState>) -> RwLockWriteGuard<'_, AppState> {
    state.write().unwrap_or_else(PoisonError::into_inner)
}

/// The app icon, shared by every window.
#[must_use]
pub fn app_icon() -> Arc<IconData> {
    Arc::clone(&ICON)
}

/// Native window id of a note.
fn note_viewport_id(id: NoteId) -> ViewportId {
    ViewportId::from_hash_of(("tack_note", id.get()))
}

/// Widget id of a note's editor.
fn editor_id(id: NoteId) -> Id {
    Id::unique(("note_editor", id.get()))
}

impl TackApp {
    /// Create the app, installing fonts, theme and zoom on the egui context.
    ///
    /// # Arguments
    ///
    /// * `cc` - eframe creation context
    /// * `store` - Notes loaded from disk
    /// * `data_path` - Where notes are saved
    /// * `status` - A startup message to show (e.g. a recovered corrupt file)
    /// * `start_hidden` - Start with every window hidden in the tray (ignored without a tray,
    ///   which would leave no way to show them)
    ///
    /// # Errors
    ///
    /// Returns an error if the background saver thread cannot be started.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut store: NoteStore,
        data_path: PathBuf,
        status: Option<String>,
        start_hidden: bool,
    ) -> std::io::Result<Self> {
        let ctx = &cc.egui_ctx;
        let bold_family = theme::install_fonts(ctx);
        store.theme.apply(ctx);
        ctx.set_zoom_factor(store.zoom.clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end()));
        let markup = store.theme.markup_theme(bold_family.clone());
        // Exports go to the user's documents, or next to the notes if there is no such folder.
        let export_parent = dirs::document_dir()
            .or_else(|| data_path.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        // A finished write may carry an error to show, so the manager window repaints after
        // each one. `Context` is a cheap handle that may be used from any thread.
        let repaint = ctx.clone();
        let saver = Saver::spawn(data_path.clone(), move || {
            repaint.request_repaint_of(ViewportId::ROOT)
        })?;
        // The app works without a tray (e.g. a desktop with no tray area), so a failure is only
        // reported, and only if there is no more important message.
        let (tray, tray_status) = match Tray::new(ctx, &ICON) {
            Ok(tray) => (Some(tray), None),
            Err(error) => (None, Some(Status::Info(format!("No tray icon: {error}")))),
        };
        // Point an existing startup entry at this copy of the app, which may have moved.
        let autostart = Autostart::for_current_user().ok();
        let refreshed = autostart
            .as_ref()
            .map(|autostart| autostart::current_exe().and_then(|exe| autostart.refresh(&exe)));
        let (starts_with_computer, autostart_status) = match refreshed {
            Some(Ok(enabled)) => (enabled, None),
            // Shown as off: turning it on rewrites the entry, which repairs it.
            Some(Err(error)) => (false, Some(Status::Error(error.to_string()))),
            None => (false, None),
        };
        // Notes trashed long enough ago are deleted for good; saving makes that stick.
        let purged = store.purge_trash(Timestamp::now()) > 0;
        // Only one startup message fits on screen, but the log keeps every one.
        let log = ErrorLog::beside(&data_path);
        let status = status.map(Status::Error);
        let startup_messages = [&status, &autostart_status, &tray_status];
        for message in startup_messages.into_iter().flatten() {
            match message {
                Status::Info(message) | Status::Error(message) => log.record(message),
            }
        }
        let mut state = AppState {
            store,
            saver,
            // `bool::then` gives `Some(Instant::now())` when true, `None` when false.
            dirty_since: purged.then(Instant::now),
            status: status.or(autostart_status).or(tray_status),
            log,
            export_parent,
            bold_family,
            markup,
            spawn_rects: HashMap::new(),
            confirming: None,
            undo: None,
            view: ListView::Notes,
            // Before `data_path` below moves into the struct.
            portable: storage::is_portable(&data_path),
            focus_note: None,
            data_path,
            backups: Vec::new(),
            selected_backup: 0,
            search: String::new(),
            quitting: false,
            autostart,
            starts_with_computer,
            windows_hidden: false,
            list_window: ListWindow::Shown,
            // A closure that captures nothing can be stored as a plain function pointer (`fn`).
            release_source: || Box::new(GitHub),
            update_checker: None,
            available_update: None,
        };
        state.follow_update_setting(ctx);
        Ok(Self {
            hide_on_start: start_hidden && tray.is_some(),
            state: Arc::new(RwLock::new(state)),
            tray,
        })
    }
}

impl eframe::App for TackApp {
    /// Apply tray clicks, and turn closing the list window into hiding it. eframe calls this
    /// every frame, and also while every window is hidden, when `ui` is not called: that is
    /// how "Show notes" brings them back. Without a tray, closing the list window quits.
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let Some(tray) = &self.tray else {
            return;
        };
        // In `logic`, `ctx.input` is the list window's (the root viewport's) input.
        let (close_requested, minimized) = ctx.input(|input| {
            let viewport = input.viewport();
            // `None` where the window system cannot tell (Wayland): never minimized to the tray.
            (viewport.close_requested(), viewport.minimized == Some(true))
        });
        // `take` reads the flag and resets it to `false`, so this happens on the first frame only.
        let hide = std::mem::take(&mut self.hide_on_start);
        let mut state = lock(&self.state);
        if hide {
            state.set_windows_visible(ctx, false);
        }
        // Actions first: a Quit queued in the same frame must let the close through.
        for action in tray.actions() {
            state.apply_tray_action(ctx, action);
        }
        if close_requested {
            state.close_to_tray(ctx);
        }
        state.follow_list_minimized(ctx, minimized);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let windows = {
            let mut state = lock(&self.state);
            state.handle_global_input(&ctx);
            state.manager_ui(ui);
            state.maybe_save(&ctx);
            state.open_windows()
        };
        // The lock is released before spawning viewports: if egui ever has to embed them
        // (backends without multi-window support), their callbacks run immediately and would
        // otherwise deadlock on it.
        for (id, builder) in windows {
            let state = Arc::clone(&self.state);
            ctx.show_viewport_deferred(note_viewport_id(id), builder, move |ui, _class| {
                lock(&state).note_ui(ui, id);
            });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        lock(&self.state).save_and_finish();
    }
}

/// Saves the notes not yet written when the app crashes; see [`save_on_panic`].
///
/// A cheap handle (`Clone` copies a pointer) to the state the windows share.
#[derive(Clone)]
pub struct CrashSaver(Arc<RwLock<AppState>>);

impl CrashSaver {
    /// Write any unsaved notes and wait until they are on disk.
    pub fn save_unsaved(&self) {
        lock(&self.0).save_and_finish();
    }
}

impl TackApp {
    /// A handle that saves this app's unsaved notes, for [`save_on_panic`].
    #[must_use]
    pub fn crash_saver(&self) -> CrashSaver {
        CrashSaver(Arc::clone(&self.state))
    }
}

/// Run `body`; if it panics, save the unsaved notes before the panic goes on.
///
/// A panic in a window happens while that window holds the shared state, so nothing can save
/// from inside the panic. Once the panic has unwound out of the GUI, the state is free again.
/// The notes are plain data, valid even if the panic interrupted an edit.
///
/// # Arguments
///
/// * `saver` - Filled in once the app exists; empty if the panic came before that
/// * `body` - Runs the GUI
///
/// # Returns
///
/// What `body` returns.
///
/// # Panics
///
/// Continues the panic from `body`, if any, after saving.
pub fn save_on_panic<T>(saver: &OnceLock<CrashSaver>, body: impl FnOnce() -> T) -> T {
    // `catch_unwind` stops a panic, like `except BaseException:` in Python. `AssertUnwindSafe`
    // promises the state seen afterwards is safe to use, which holds as explained above.
    std::panic::catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|panic| {
        if let Some(saver) = saver.get() {
            saver.save_unsaved();
        }
        std::panic::resume_unwind(panic)
    })
}

impl AppState {
    /// Show `status` at the top of the list window, logging it if it is a new error.
    ///
    /// An error already on screen is not logged again, so a disk that keeps failing on every
    /// save fills the log with one line, not hundreds.
    fn set_status(&mut self, status: Status) {
        if let Status::Error(message) = &status
            && self.status.as_ref() != Some(&status)
        {
            self.log.record(message);
        }
        self.status = Some(status);
    }

    /// Write any unsaved notes, then wait for the saver thread to finish writing.
    ///
    /// Used when the app ends, normally or by a crash. Errors are not shown: no window is left
    /// to show them in.
    fn save_and_finish(&mut self) {
        if self.dirty_since.is_some() {
            self.save_now();
        }
        self.saver.finish();
    }

    /// Record that there are unsaved changes.
    fn mark_dirty(&mut self) {
        self.dirty_since.get_or_insert_with(Instant::now);
    }

    /// Hand a snapshot of the notes to the saver thread.
    ///
    /// Serializing takes about a millisecond for a megabyte of notes; writing and flushing to
    /// the disk, the slow part, happens on the saver thread.
    fn save_now(&mut self) {
        self.dirty_since = None;
        self.saver.save(storage::to_bytes(&self.store));
    }

    /// Show the outcome of the latest finished write, then save once [`SAVE_DELAY`] has passed
    /// since the first unsaved change.
    fn maybe_save(&mut self, ctx: &Context) {
        match self.saver.latest_result() {
            Some(Err(error)) => {
                self.set_status(Status::Error(format!("Could not save notes: {error}")));
            }
            // The notes are safe now, so an older error no longer applies.
            Some(Ok(())) if matches!(self.status, Some(Status::Error(_))) => self.status = None,
            Some(Ok(())) | None => {}
        }
        let Some(since) = self.dirty_since else {
            return;
        };
        let elapsed = since.elapsed();
        if elapsed >= SAVE_DELAY {
            self.save_now();
            // Refresh titles in the manager list.
            ctx.request_repaint_of(ViewportId::ROOT);
        } else {
            ctx.request_repaint_after(SAVE_DELAY - elapsed);
        }
    }

    /// Handle input that works in every window: Ctrl+scroll zoom and Ctrl+N.
    fn handle_global_input(&mut self, ctx: &Context) {
        let (zoom_delta, new_note) =
            ctx.input_mut(|input| (input.zoom_delta(), input.consume_shortcut(&NEW_NOTE)));
        if (zoom_delta - 1.0).abs() > f32::EPSILON {
            let zoom =
                (ctx.zoom_factor() * zoom_delta).clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
            ctx.set_zoom_factor(zoom);
        }
        // Also catches egui's built-in Ctrl+Plus/Minus keyboard zoom.
        let zoom = ctx.zoom_factor();
        if (zoom - self.store.zoom).abs() > f32::EPSILON {
            self.store.zoom = zoom;
            self.mark_dirty();
        }
        if new_note {
            self.store.create_note();
            self.mark_dirty();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        // Files dropped on any window. Cloning the list (cheap shared handles) only when there
        // is one keeps the common frame allocation-free.
        let dropped = ctx.input(|input| {
            let files = &input.raw.dropped_files;
            (!files.is_empty()).then(|| files.clone())
        });
        if let Some(files) = dropped {
            self.import_files(&files);
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// Add each dropped Markdown or text file as a closed note and report the outcome.
    fn import_files(&mut self, files: &[DroppedFileHandle]) {
        let mut imported = 0_usize;
        let mut first_error = None;
        let mut failed = 0_usize;
        for file in files {
            match import::import_file(&mut self.store, file.path(), file.bytes()) {
                Ok(_) => imported += 1,
                Err(error) => {
                    failed += 1;
                    first_error.get_or_insert(error);
                }
            }
        }
        if imported > 0 {
            self.mark_dirty();
        }
        let noun = |count: usize| if count == 1 { "note" } else { "notes" };
        let status = match first_error {
            None => Status::Info(format!("Imported {imported} {}.", noun(imported))),
            Some(error) => {
                let others = match failed {
                    1 => String::new(),
                    _ => format!(" (and {} more)", failed - 1),
                };
                Status::Error(format!(
                    "Imported {imported} {}; {error}{others}.",
                    noun(imported)
                ))
            }
        };
        self.set_status(status);
    }

    /// Switch theme and repaint every window.
    fn set_theme(&mut self, ctx: &Context, theme: AppTheme) {
        self.store.theme = theme;
        theme.apply(ctx);
        self.markup = theme.markup_theme(self.bold_family.clone());
        self.mark_dirty();
        for id in self.spawn_rects.keys() {
            ctx.request_repaint_of(note_viewport_id(*id));
        }
    }

    /// Close a note window, deleting the note if it is empty.
    fn close_note(&mut self, id: NoteId) {
        self.spawn_rects.remove(&id);
        if self
            .store
            .get(id)
            .is_some_and(|note| note.text.trim().is_empty())
        {
            self.store.remove(id);
        } else if let Some(note) = self.store.get_mut(id) {
            note.open = false;
        }
        self.mark_dirty();
    }

    /// Builders for every open note window.
    fn open_windows(&mut self) -> Vec<(NoteId, ViewportBuilder)> {
        let Self {
            store,
            spawn_rects,
            windows_hidden,
            ..
        } = self;
        spawn_rects.retain(|id, _| store.get(*id).is_some_and(|note| note.open));
        store
            .notes
            .iter()
            .filter(|note| note.open)
            .map(|note| {
                let spawn = *spawn_rects.entry(note.id).or_insert(note.rect);
                // A window opened while the others are hidden (e.g. at a hidden start) starts
                // hidden too: a hide command sent before the window exists would be lost.
                (
                    note.id,
                    note_builder(note, spawn).with_visible(!*windows_hidden),
                )
            })
            .collect()
    }

    /// Draw the manager window listing all notes.
    fn manager_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.take_update_result();
        // The footer is laid out first so the note list cannot push it out of the window.
        let has_notes = self.store.active().next().is_some();
        let view = self.view;
        let trash_label = format!("Trash ({})", self.store.trash_len());
        let (export, picked_view) = egui::Panel::bottom("manager_footer")
            .show(ui, |ui| {
                // The zoom keys are listed in Settings, with the other shortcuts.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Right to left: Export is drawn first, so it sits at the far right.
                    let export = ui
                        .add_enabled(has_notes, Button::new("Export").small())
                        .on_hover_text("Save every note as a Markdown file in Documents")
                        .clicked();
                    let mut picked = None;
                    for (target, label, hover) in [
                        (ListView::Trash, trash_label.as_str(), "Show deleted notes"),
                        (
                            ListView::Settings,
                            "Settings",
                            "About Tack, settings, shortcuts",
                        ),
                    ] {
                        let shown = view == target;
                        let button = ui.add(Button::selectable(shown, label).small());
                        if button.on_hover_text(hover).clicked() {
                            // Clicking the open view's button goes back to the notes.
                            picked = Some(if shown { ListView::Notes } else { target });
                        }
                    }
                    (export, picked)
                })
                .inner
            })
            .inner;
        if export {
            self.export_notes();
        }
        if let Some(picked) = picked_view {
            self.apply_list_action(&ctx, ListAction::Show(picked));
        }
        // Escape leaves Trash or Settings, unless it is closing a drop-down first.
        let leave = self.view != ListView::Notes
            && !egui::Popup::is_any_open(&ctx)
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        if leave {
            self.apply_list_action(&ctx, ListAction::Show(ListView::Notes));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            let mut theme = self.store.theme;
            // Both closures borrow `self`, so they only report clicks; the actions run after.
            let (new_note, gather) = egui::Sides::new().show(
                ui,
                |ui| {
                    ui.button("+ New note")
                        .on_hover_ui(|ui| {
                            ui.label(format!("New note ({})", ctx.format_shortcut(&NEW_NOTE)));
                        })
                        .clicked()
                },
                |ui| {
                    let gather = ui
                        .button("Gather")
                        .on_hover_text("Move all open notes next to this window")
                        .clicked();
                    egui::ComboBox::from_id_salt("theme")
                        .selected_text(theme.label())
                        .show_ui(ui, |ui| {
                            for option in AppTheme::ALL {
                                ui.selectable_value(&mut theme, option, option.label());
                            }
                        })
                        .response
                        // No visible label sits next to the picker, so name it for screen
                        // readers.
                        .accessible_name("Theme");
                    gather
                },
            );
            if new_note {
                self.store.create_note();
                self.mark_dirty();
            }
            if gather {
                self.gather_notes(&ctx);
            }
            if theme != self.store.theme {
                self.set_theme(&ctx, theme);
            }
            ui.separator();

            if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
                ui.strong("Drop Markdown or text files to import them as notes.");
            }
            match &self.status {
                Some(Status::Info(message)) => {
                    ui.label(message);
                }
                Some(Status::Error(message)) => {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                }
                None => {}
            }
            if let Some(release) = &self.available_update {
                ui.horizontal(|ui| {
                    ui.label(format!("Tack {} is available.", release.version));
                    ui.hyperlink_to("Download", &release.url)
                        .on_hover_text("Open the release page in your browser");
                });
            }
            let action = match self.view {
                ListView::Notes => self.notes_ui(ui, has_notes),
                ListView::Trash => self.trash_ui(ui),
                ListView::Settings => {
                    self.settings_ui(ui);
                    None
                }
            };
            if let Some(action) = action {
                self.apply_list_action(&ctx, action);
            }
        });
    }

    /// Draw the notes part of the list window: Undo, search, sort and the notes.
    ///
    /// # Returns
    ///
    /// The action the user chose, if any.
    fn notes_ui(&mut self, ui: &mut Ui, has_notes: bool) -> Option<ListAction> {
        let mut action = None;
        let undoable = self
            .undo
            .and_then(|undo| self.store.get(undo.id))
            .filter(|note| note.trashed.is_some());
        if let Some(note) = undoable {
            let (_, undo) = egui::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| ui.label(format!("Moved \"{}\" to the trash.", note.title())),
                |ui| ui.small_button("Undo").clicked(),
            );
            if undo {
                action = Some(ListAction::Undo);
            }
        }
        let mut sort = self.store.sort;
        let mut down_from_search = false;
        if has_notes {
            // Right to left: the sort picker takes its width, the search box the rest. The
            // `horizontal` row limits it to one line; alone it would fill the window height.
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("sort")
                        .selected_text(sort.label())
                        .show_ui(ui, |ui| {
                            for option in NoteSort::ALL {
                                ui.selectable_value(&mut sort, option, option.label());
                            }
                        })
                        .response
                        .on_hover_text("Order of the list (starred notes come first)")
                        .accessible_name("Sort notes");
                    let search = ui
                        .add(
                            TextEdit::singleline(&mut self.search)
                                .hint_text("Search notes")
                                .desired_width(ui.available_width()),
                        )
                        .accessible_name("Search notes");
                    down_from_search =
                        search.has_focus() && ui.input(|input| input.key_pressed(Key::ArrowDown));
                });
            });
        } else {
            ui.weak("No notes yet. Click \"+ New note\" or press Ctrl+N.");
        }
        // Lowercased once per frame; each note is then compared without allocating.
        let query = self.search.trim().to_lowercase();
        let now = Timestamp::now();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let listed = self.store.listed(&query);
                // Asked for last frame; dropped if that note is no longer listed.
                let focus_pending = self.focus_note.take();
                for (index, entry) in listed.iter().enumerate() {
                    let (row_action, title) = note_row(ui, entry, now);
                    // Down in the search box goes to the first note.
                    let focus_here =
                        (down_from_search && index == 0) || focus_pending == Some(entry.note.id);
                    if focus_here {
                        ui.memory_mut(|memory| memory.request_focus(title));
                    }
                    let trashed = matches!(row_action, Some(ListAction::Trash(_)));
                    if trashed && ui.memory(|memory| memory.has_focus(title)) {
                        // Deleting from the keyboard leaves focus in the list, on the note
                        // that takes this one's place (the one above it at the end of the
                        // list). Next frame: widget ids follow the layout, which changes once
                        // this note is gone and the Undo line appears.
                        let neighbor = listed
                            .get(index + 1)
                            .or_else(|| listed.get(index.checked_sub(1)?));
                        self.focus_note = neighbor.map(|entry| entry.note.id);
                    }
                    action = row_action.or(action);
                }
                if listed.is_empty() && has_notes {
                    ui.weak("No matching notes.");
                }
            });
        if sort != self.store.sort {
            self.store.sort = sort;
            self.mark_dirty();
        }
        action
    }

    /// Draw the daily backup picker and its Restore button, if there are backups.
    ///
    /// # Returns
    ///
    /// [`ListAction::RestoreBackup`] if Restore was clicked.
    fn backups_ui(&mut self, ui: &mut Ui) -> Option<ListAction> {
        let selected = self.backups.get(self.selected_backup)?;
        let shown = self.selected_backup;
        let mut picked = shown;
        let (_, restore) = egui::Sides::new().show(
            ui,
            |ui| {
                ui.label("Backup");
                egui::ComboBox::from_id_salt("backup")
                    .selected_text(selected.date.as_str())
                    .show_ui(ui, |ui| {
                        for (index, backup) in self.backups.iter().enumerate() {
                            ui.selectable_value(&mut picked, index, backup.date.as_str());
                        }
                    })
                    .response
                    .on_hover_text("Daily copies of all notes (dates in UTC)")
                    .accessible_name("Backup date");
            },
            |ui| {
                // The backup shown when the frame began: picking another cannot happen in the
                // same frame as clicking Restore.
                let confirm = Confirm::RestoreBackup(shown);
                let label = confirm_label(ui, "Restore", self.confirming, confirm);
                ui.small_button(label)
                    .on_hover_text("Replace all notes with this backup")
                    .clicked()
            },
        );
        self.selected_backup = picked;
        restore.then_some(ListAction::RestoreBackup(shown))
    }

    /// Read the list of daily backups again, newest selected.
    fn refresh_backups(&mut self) {
        self.selected_backup = 0;
        match backup::list(&self.data_path) {
            Ok(backups) => self.backups = backups,
            Err(error) => {
                self.backups.clear();
                self.set_status(Status::Error(format!("Could not list backups: {error}")));
            }
        }
    }

    /// Replace every note with the backup at `index` in `backups`, keeping the current theme,
    /// zoom and update setting, and report the outcome.
    fn restore_backup(&mut self, index: usize) {
        let Some(chosen) = self.backups.get(index) else {
            return;
        };
        let restored = backup::restore(&self.data_path, chosen);
        let status = match restored {
            Ok(mut store) => {
                store.theme = self.store.theme;
                store.zoom = self.store.zoom;
                store.check_updates = self.store.check_updates;
                let message = format!(
                    "Restored the backup from {}. The notes it replaced were saved as \
                     backups/notes-before-restore.json.",
                    chosen.date
                );
                self.store = store;
                self.undo = None;
                self.mark_dirty();
                Status::Info(message)
            }
            Err(error) => Status::Error(format!("Could not restore the backup: {error}")),
        };
        self.set_status(status);
    }

    /// Draw the trash part of the list window: backups, Empty trash and the trashed notes.
    ///
    /// # Returns
    ///
    /// The action the user chose, if any.
    fn trash_ui(&mut self, ui: &mut Ui) -> Option<ListAction> {
        let mut action = self.backups_ui(ui);
        let trashed = self.store.trashed();
        let (_, empty) = egui::Sides::new().show(
            ui,
            |ui| ui.weak(format!("Deleted for good after {TRASH_DAYS} days.")),
            |ui| {
                let label = confirm_label(ui, "Empty trash", self.confirming, Confirm::EmptyTrash);
                ui.add_enabled(!trashed.is_empty(), Button::new(label).small())
                    .clicked()
            },
        );
        if empty {
            action = Some(ListAction::EmptyTrash);
        }
        let now = Timestamp::now();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for entry in &trashed {
                    action = trash_row(ui, entry, self.confirming, now).or(action);
                }
                if trashed.is_empty() {
                    ui.weak("The trash is empty.");
                }
            });
        action
    }

    /// Draw the settings part of the list window: the version, where the notes are kept, the
    /// startup and update settings, and the keyboard shortcuts.
    fn settings_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let folder = self.data_path.parent().unwrap_or(&self.data_path);
        let mut starts_with_computer = self.starts_with_computer;
        let mut check_updates = self.store.check_updates;
        let mut open_folder = false;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Sides::new().show(
                    ui,
                    |ui| ui.strong(format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"))),
                    |ui| ui.hyperlink_to("Project page", env!("CARGO_PKG_REPOSITORY")),
                );
                ui.separator();
                egui::Sides::new().show(
                    ui,
                    |ui| ui.label("Notes folder"),
                    |ui| {
                        open_folder = ui
                            .small_button("Open")
                            .on_hover_text("Show the folder in the file manager")
                            .clicked();
                    },
                );
                ui.weak(folder.display().to_string());
                if self.portable {
                    ui.label(format!(
                        "Portable mode: the {PORTABLE_DIR} folder next to Tack."
                    ));
                }
                ui.weak(format!(
                    "Backups are in its backups folder, and errors are logged to {LOG_FILE_NAME}."
                ));
                ui.separator();
                if self.autostart.is_some() {
                    ui.checkbox(&mut starts_with_computer, "Start with computer")
                        .on_hover_text("Start Tack in the tray when you sign in");
                }
                ui.checkbox(&mut check_updates, "Check for updates")
                    .on_hover_text(
                        "Once a day, ask GitHub whether a newer Tack is out. Nothing about you \
                         or your notes is sent, and nothing is installed.",
                    );
                ui.separator();
                ui.strong("Keyboard shortcuts");
                shortcuts_grid(ui, &ctx);
            });
        if open_folder && let Err(error) = open_in_file_manager(folder) {
            self.set_status(Status::Error(format!("Could not open the folder: {error}")));
        }
        if starts_with_computer != self.starts_with_computer {
            self.set_starts_with_computer(starts_with_computer);
        }
        if check_updates != self.store.check_updates {
            self.store.check_updates = check_updates;
            self.mark_dirty();
            self.follow_update_setting(&ctx);
        }
    }

    /// Write every note as a Markdown file into a new folder and report where.
    fn export_notes(&mut self) {
        let status = match export::export_markdown(&self.store, &self.export_parent) {
            Ok((dir, count)) => {
                let noun = if count == 1 { "note" } else { "notes" };
                Status::Info(format!("Exported {count} {noun} to {}", dir.display()))
            }
            Err(error) => Status::Error(format!("Could not export notes: {error}")),
        };
        self.set_status(status);
    }

    /// Turn starting with the computer on or off, showing an error if that fails.
    fn set_starts_with_computer(&mut self, enabled: bool) {
        let Some(autostart) = &self.autostart else {
            return;
        };
        match autostart::current_exe().and_then(|exe| autostart.set_enabled(enabled, &exe)) {
            Ok(()) => self.starts_with_computer = enabled,
            Err(error) => {
                self.set_status(Status::Error(format!(
                    "Could not change the startup setting: {error}"
                )));
            }
        }
    }

    /// Start or stop the update check to match the saved setting.
    fn follow_update_setting(&mut self, ctx: &Context) {
        if !self.store.check_updates {
            // Dropping the checker stops its thread.
            self.update_checker = None;
            self.available_update = None;
            return;
        }
        if self.update_checker.is_some() {
            return;
        }
        let repaint = ctx.clone();
        let spawned = UpdateChecker::spawn(
            (self.release_source)(),
            Version::current(),
            CHECK_INTERVAL,
            move || repaint.request_repaint_of(ViewportId::ROOT),
        );
        match spawned {
            Ok(checker) => self.update_checker = Some(checker),
            Err(error) => self.set_status(Status::Error(format!(
                "Could not start the update check: {error}"
            ))),
        }
    }

    /// Pick up the newest update check: remember a newer release, or log why it failed.
    ///
    /// A failed check is not shown: being offline is normal, and the next check is a day later.
    fn take_update_result(&mut self) {
        let Some(result) = self
            .update_checker
            .as_ref()
            .and_then(UpdateChecker::latest_result)
        else {
            return;
        };
        match result {
            // `None` when this build is the newest, which also clears an older find.
            Ok(release) => self.available_update = release,
            Err(error) => self.log.record(&format!("Update check failed: {error}")),
        }
    }

    /// Carry out an action chosen in the tray menu.
    fn apply_tray_action(&mut self, ctx: &Context, action: TrayAction) {
        match action {
            TrayAction::NewNote => {
                // The list window must be visible to open the new note's window.
                self.set_windows_visible(ctx, true);
                self.store.create_note();
                self.mark_dirty();
            }
            TrayAction::ShowAll => self.set_windows_visible(ctx, true),
            TrayAction::HideAll => self.set_windows_visible(ctx, false),
            // Closing the list window exits the app, saving first (see `on_exit`). The flag
            // stops `close_to_tray` from turning this close into a hide.
            TrayAction::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            }
        }
    }

    /// Answer a request to close the list window while a tray icon exists: hide every window
    /// and keep running in the tray, unless the close came from the tray's Quit.
    fn close_to_tray(&mut self, ctx: &Context) {
        if self.quitting {
            return;
        }
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::CancelClose);
        self.set_windows_visible(ctx, false);
    }

    /// Show (and bring to the front) or hide the list window and every open note window.
    fn set_windows_visible(&mut self, ctx: &Context, visible: bool) {
        self.windows_hidden = !visible;
        let notes = self.spawn_rects.keys().map(|&id| note_viewport_id(id));
        for viewport in std::iter::once(ViewportId::ROOT).chain(notes) {
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::Visible(visible));
            // A list window minimized to the tray comes back as it was before minimizing.
            if visible && viewport == ViewportId::ROOT && self.list_window == ListWindow::InTray {
                ctx.send_viewport_cmd_to(viewport, ViewportCommand::Minimized(false));
                self.list_window = ListWindow::Restoring;
            }
            if visible {
                ctx.send_viewport_cmd_to(viewport, ViewportCommand::Focus);
            }
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Hide the list window when it is minimized, so it waits in the tray instead of the
    /// taskbar; the note windows stay as they are. Called every frame while a tray exists.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The egui context
    /// * `minimized` - Whether the window system reports the list window minimized
    fn follow_list_minimized(&mut self, ctx: &Context, minimized: bool) {
        match (self.list_window, minimized) {
            (ListWindow::Shown, true) => {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(false));
                self.list_window = ListWindow::InTray;
            }
            (ListWindow::Restoring, false) => self.list_window = ListWindow::Shown,
            (ListWindow::Shown, false) | (ListWindow::InTray | ListWindow::Restoring, _) => {}
        }
    }

    /// Line up every open note next to the manager window.
    ///
    /// Recovers notes whose saved position is off-screen, e.g. after a monitor was unplugged.
    /// egui cannot list monitor positions, so the manager window, which is visible by
    /// definition when this is clicked, is the reference point.
    fn gather_notes(&self, ctx: &Context) {
        let origin = ctx
            .input(|input| input.viewport().outer_rect)
            .map_or(Pos2::ZERO, |rect| rect.min);
        let open_notes = self.store.notes.iter().filter(|note| note.open);
        for (index, note) in open_notes.enumerate() {
            let viewport = note_viewport_id(note.id);
            let position = gather_position(origin, index);
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::OuterPosition(position));
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::Focus);
        }
    }

    /// Apply a click from the list window.
    fn apply_list_action(&mut self, ctx: &Context, action: ListAction) {
        // Any click other than the confirming one cancels a pending delete for good.
        let confirming = self.confirming.take();
        match action {
            ListAction::Open(id) => {
                if let Some(note) = self.store.get_mut(id) {
                    if note.open {
                        ctx.send_viewport_cmd_to(note_viewport_id(id), ViewportCommand::Focus);
                    } else {
                        note.open = true;
                        self.mark_dirty();
                    }
                }
            }
            ListAction::ToggleStar(id) => {
                if let Some(note) = self.store.get_mut(id) {
                    note.starred = !note.starred;
                    self.mark_dirty();
                }
            }
            ListAction::Trash(id) => {
                if let Some(was_open) = self.store.trash(id, Timestamp::now()) {
                    self.undo = Some(TrashedNote { id, was_open });
                    self.mark_dirty();
                }
            }
            ListAction::Undo => {
                // `take` empties `self.undo` and hands back what it held.
                if let Some(TrashedNote { id, was_open }) = self.undo.take() {
                    self.store.restore(id, was_open);
                    self.mark_dirty();
                }
            }
            ListAction::Restore(id) => {
                self.store.restore(id, false);
                self.mark_dirty();
            }
            ListAction::Delete(id) if confirming == Some(Confirm::Delete(id)) => {
                self.store.remove(id);
                self.mark_dirty();
            }
            ListAction::Delete(id) => self.confirming = Some(Confirm::Delete(id)),
            ListAction::EmptyTrash if confirming == Some(Confirm::EmptyTrash) => {
                self.store.empty_trash();
                self.mark_dirty();
            }
            ListAction::EmptyTrash => self.confirming = Some(Confirm::EmptyTrash),
            ListAction::RestoreBackup(index)
                if confirming == Some(Confirm::RestoreBackup(index)) =>
            {
                self.restore_backup(index);
            }
            ListAction::RestoreBackup(index) => {
                self.confirming = Some(Confirm::RestoreBackup(index));
            }
            ListAction::Show(view) => {
                self.view = view;
                if view == ListView::Trash {
                    self.refresh_backups();
                }
            }
        }
    }

    /// Draw the contents of one note window.
    fn note_ui(&mut self, ui: &mut Ui, id: NoteId) {
        let ctx = ui.ctx().clone();
        self.handle_global_input(&ctx);
        let (close_requested, minimized, focused, outer, inner) = ctx.input(|input| {
            let viewport = input.viewport();
            (
                viewport.close_requested(),
                viewport.minimized == Some(true),
                viewport.focused,
                viewport.outer_rect,
                viewport.inner_rect,
            )
        });
        if close_requested {
            self.close_note(id);
            ctx.request_repaint_of(ViewportId::ROOT);
            return;
        }

        let Self { store, markup, .. } = self;
        let Some(note) = store.get_mut(id) else {
            return;
        };
        let mut changed = false;
        // Minimized windows report bogus positions on Windows, so only track visible ones.
        if !minimized && let (Some(outer), Some(inner)) = (outer, inner) {
            let rect = WindowRect {
                x: outer.min.x,
                y: outer.min.y,
                width: inner.width(),
                height: inner.height(),
            };
            if note.rect != Some(rect) {
                note.rect = Some(rect);
                changed = true;
            }
        }

        let accent = note.color.accent();
        let body_fill = ui.visuals().panel_fill.lerp_to_gamma(accent, BODY_TINT);
        let command = egui::Panel::top("toolbar")
            .frame(
                Frame::new()
                    .fill(accent)
                    .inner_margin(Margin::symmetric(6, 4)),
            )
            .show_separator_line(false)
            .show(ui, |ui| toolbar(ui, note, &mut changed))
            .inner;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(body_fill).inner_margin(Margin::same(8)))
            .show(ui, |ui| {
                if editor::show(ui, editor_id(id), &mut note.text, markup, command) {
                    changed = true;
                    note.modified = Some(Timestamp::now());
                    let title = note.title();
                    let stale = ui.input(|input| input.viewport().title.as_deref() != Some(&title));
                    if stale {
                        ctx.send_viewport_cmd(ViewportCommand::Title(title.into_owned()));
                    }
                }
            });
        match focused {
            // Clicking anywhere in a focused note (or focusing its window) puts the caret in it.
            Some(true) => {
                if ctx.memory(|memory| memory.focused().is_none()) {
                    ctx.memory_mut(|memory| memory.request_focus(editor_id(id)));
                }
            }
            // A note the user left lets go of the caret, so its blinking stops repainting the
            // window. On Windows a pinned (topmost) note that kept repainting starved every
            // other Tack window of redraws: the list window stopped reacting to clicks and keys.
            Some(false) => ctx.memory_mut(|memory| memory.surrender_focus(editor_id(id))),
            // Unknown (some platforms and the GUI tests never report window focus): leave it.
            None => {}
        }

        if changed {
            self.mark_dirty();
        }
        self.maybe_save(&ctx);
    }
}

/// Where "Gather" puts the note at `index`: a diagonal cascade starting just past `origin`.
fn gather_position(origin: Pos2, index: usize) -> Pos2 {
    // `as f32` converts the counter to a float; note counts are far below f32's exact range.
    origin + GATHER_STEP * (index + 1) as f32
}

/// Window builder for a note.
fn note_builder(note: &Note, spawn: Option<WindowRect>) -> ViewportBuilder {
    let builder = ViewportBuilder::default()
        .with_title(note.title())
        .with_app_id(APP_ID)
        .with_icon(app_icon())
        .with_min_inner_size(MIN_NOTE_SIZE)
        .with_window_level(if note.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
    match spawn {
        Some(rect) => builder
            .with_position([rect.x, rect.y])
            .with_inner_size([rect.width, rect.height]),
        None => builder.with_inner_size(DEFAULT_NOTE_SIZE),
    }
}

/// Restyle `ui` for a toolbar of `color`: contrasting text and subtle hover fills.
fn style_toolbar(ui: &mut Ui, color: NoteColor) {
    // Compact spacing so every button fits in the minimum note width.
    ui.spacing_mut().item_spacing.x = 2.0;
    ui.spacing_mut().button_padding.x = 5.0;
    let visuals = ui.visuals_mut();
    visuals.override_text_color = Some(toolbar_text(color));
    visuals.selection.bg_fill = toolbar_highlight(color, 60);
    let widgets = &mut visuals.widgets;
    for (widget, fill) in [
        (&mut widgets.inactive, Color32::TRANSPARENT),
        (&mut widgets.hovered, toolbar_highlight(color, 30)),
        (&mut widgets.active, toolbar_highlight(color, 60)),
        (&mut widgets.open, toolbar_highlight(color, 60)),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = Stroke::NONE;
    }
}

/// Draw the note toolbar.
///
/// # Returns
///
/// The formatting command clicked this frame, if any. Sets `changed` when color or pin changed.
fn toolbar(ui: &mut Ui, note: &mut Note, changed: &mut bool) -> Option<EditCommand> {
    style_toolbar(ui, note.color);
    let ctx = ui.ctx().clone();
    let (command, ()) = egui::Sides::new().show(
        ui,
        |ui| {
            let mut command = None;
            for spec in &COMMANDS {
                let button = ui.button(spec.command.button_text()).on_hover_ui(|ui| {
                    let shortcut = ctx.format_shortcut(&spec.shortcut);
                    ui.label(format!("{} ({shortcut})", spec.description));
                });
                if button.clicked() {
                    command = Some(spec.command);
                }
            }
            command
        },
        |ui| {
            let pin = ui.toggle_value(&mut note.always_on_top, "Pin");
            *changed |= pin
                .on_hover_text("Keep this note above other windows")
                .changed();
            ui.menu_button("Color", |ui| {
                for color in NoteColor::ALL {
                    let label = RichText::new(color.label()).color(toolbar_text(color));
                    let swatch = Button::new(label).fill(color.accent());
                    if ui.add(swatch).clicked() {
                        note.color = color;
                        *changed = true;
                        ui.close();
                    }
                }
            });
        },
    );
    command
}

/// Draw the keyboard shortcuts as a two-column table: what it does, and the keys.
fn shortcuts_grid(ui: &mut Ui, ctx: &Context) {
    // `format_shortcut` spells the keys the platform's way ("Ctrl+B"); the rest are mouse or
    // list keys with no `KeyboardShortcut`.
    let shortcut = |keys: &KeyboardShortcut| ctx.format_shortcut(keys);
    let rows = std::iter::once(("New note", shortcut(&NEW_NOTE)))
        .chain(
            COMMANDS
                .iter()
                .map(|spec| (spec.description, shortcut(&spec.shortcut))),
        )
        .chain([
            ("List: next / previous note", String::from("Down / Up")),
            ("List: open the note", String::from("Enter")),
            ("List: move the note to the trash", String::from("Delete")),
            ("Leave Trash or Settings", String::from("Escape")),
            (
                "Indent / outdent a list item",
                String::from("Tab / Shift+Tab"),
            ),
            ("Open a link", String::from("Ctrl+click")),
            ("Zoom", String::from("Ctrl+scroll, Ctrl+Plus / Ctrl+Minus")),
            ("Reset the zoom", String::from("Ctrl+0")),
        ]);
    egui::Grid::new("shortcuts")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for (action, keys) in rows {
                ui.label(action);
                ui.label(keys);
                ui.end_row();
            }
        });
}

/// The command that shows `folder` in the system's file manager.
fn file_manager_command(folder: &Path) -> Command {
    // Explorer on Windows; elsewhere `xdg-open`, which opens the desktop's own file manager.
    let program = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut command = Command::new(program);
    command.arg(folder);
    command
}

/// Show `folder` in the system's file manager, without waiting for it.
///
/// # Errors
///
/// Returns an error if the file manager cannot be started.
fn open_in_file_manager(folder: &Path) -> std::io::Result<()> {
    let mut child = file_manager_command(folder).spawn()?;
    // Waiting collects the exit status, so no finished process is left behind on Linux; a
    // short-lived thread does it, as the file manager may stay open.
    std::thread::Builder::new()
        .name(String::from("tack-file-manager"))
        .spawn(move || child.wait())?;
    Ok(())
}

/// Draw the small color bar at the start of a list row.
fn color_swatch(ui: &mut Ui, color: NoteColor) {
    let (swatch, _) = ui.allocate_exact_size(egui::vec2(6.0, 18.0), Sense::hover());
    ui.painter().rect_filled(swatch, 2.0, color.accent());
}

/// Add a tooltip such as "Edited 5 minutes ago" to `response` when `when` is known.
fn age_tooltip(
    response: Response,
    verb: &str,
    when: Option<Timestamp>,
    now: Timestamp,
) -> Response {
    match when {
        // `on_hover_ui` builds the text only while hovered, not for every row every frame.
        Some(when) => response.on_hover_ui(|ui| {
            ui.label(format!("{verb} {}", when.ago(now)));
        }),
        None => response,
    }
}

/// The label of a button that deletes for good: `text`, or a red "Confirm" while `action` is
/// waiting for its second click.
fn confirm_label(ui: &Ui, text: &str, confirming: Option<Confirm>, action: Confirm) -> RichText {
    if confirming == Some(action) {
        RichText::new("Confirm").color(ui.visuals().error_fg_color)
    } else {
        RichText::new(text)
    }
}

/// Draw one row of the notes list.
///
/// With the keyboard: the arrow keys move between rows (egui moves focus to the nearest
/// widget), Enter or Space opens the focused note, and Delete moves it to the trash.
///
/// # Returns
///
/// The action the user triggered on this row, if any, and its title button, the widget that
/// takes the keyboard focus for the row.
fn note_row(ui: &mut Ui, entry: &ListedNote<'_>, now: Timestamp) -> (Option<ListAction>, Id) {
    let note = entry.note;
    let ((open, delete_key, title_id), (star, delete)) =
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                color_swatch(ui, note.color);
                let button = Button::selectable(note.open, entry.title.as_ref()).truncate();
                let title = ui.add(button);
                // egui does not scroll to a widget the keyboard focuses; this keeps it in view.
                // (`gained_focus` misses focus moved by the arrow keys, which egui applies at
                // the end of a frame.)
                if title.has_focus() && !ui.clip_rect().contains_rect(title.rect) {
                    title.scroll_to_me(None);
                }
                let delete_key = title.has_focus()
                    && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Delete));
                let id = title.id;
                (
                    age_tooltip(title, "Edited", note.modified, now).clicked(),
                    delete_key,
                    id,
                )
            },
            |ui| {
                // Right to left: Delete is drawn first, so it sits at the far right.
                let delete = ui
                    .small_button("Delete")
                    .on_hover_text("Move to the trash")
                    .clicked();
                let star = ui
                    .add(Button::selectable(note.starred, "Star").small())
                    .on_hover_text("List this note first")
                    .clicked();
                (star, delete)
            },
        );
    let action = match (open, star, delete || delete_key) {
        (_, _, true) => Some(ListAction::Trash(note.id)),
        (_, true, false) => Some(ListAction::ToggleStar(note.id)),
        (true, false, false) => Some(ListAction::Open(note.id)),
        (false, false, false) => None,
    };
    (action, title_id)
}

/// Draw one row of the trash list.
///
/// # Returns
///
/// The action the user triggered on this row, if any.
fn trash_row(
    ui: &mut Ui,
    entry: &ListedNote<'_>,
    confirming: Option<Confirm>,
    now: Timestamp,
) -> Option<ListAction> {
    let note = entry.note;
    let (_, (restore, delete)) = egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            color_swatch(ui, note.color);
            let title = ui.add(egui::Label::new(entry.title.as_ref()).truncate());
            age_tooltip(title, "Deleted", note.trashed, now);
        },
        |ui| {
            let label = confirm_label(ui, "Delete", confirming, Confirm::Delete(note.id));
            let delete = ui
                .small_button(label)
                .on_hover_text("Delete for good")
                .clicked();
            let restore = ui.small_button("Restore").clicked();
            (restore, delete)
        },
    );
    match (restore, delete) {
        (_, true) => Some(ListAction::Delete(note.id)),
        (true, false) => Some(ListAction::Restore(note.id)),
        (false, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_notes(count: usize) -> AppState {
        let mut store = NoteStore::default();
        for _ in 0..count {
            store.create_note();
        }
        AppState {
            store,
            // Never asked to save, so it never writes to this empty path.
            saver: Saver::spawn(PathBuf::new(), || {}).expect("saver thread"),
            dirty_since: None,
            status: None,
            // An empty path cannot be opened, so tests never write a log.
            log: ErrorLog::at(PathBuf::new()),
            export_parent: PathBuf::new(),
            bold_family: None,
            markup: AppTheme::Dark.markup_theme(None),
            spawn_rects: HashMap::new(),
            confirming: None,
            undo: None,
            view: ListView::Notes,
            portable: false,
            focus_note: None,
            data_path: PathBuf::new(),
            backups: Vec::new(),
            selected_backup: 0,
            search: String::new(),
            quitting: false,
            autostart: None,
            starts_with_computer: false,
            windows_hidden: false,
            list_window: ListWindow::Shown,
            release_source: || Box::new(NewRelease),
            update_checker: None,
            available_update: None,
        }
    }

    /// Always answers that Tack 99.0.0 is out, so no test reaches the network.
    struct NewRelease;

    impl ReleaseSource for NewRelease {
        fn latest_json(&mut self) -> Result<String, crate::update::UpdateError> {
            Ok(String::from(
                r#"{"tag_name":"v99.0.0",
                   "html_url":"https://github.com/BrandonG2001/tack/releases/tag/v99.0.0"}"#,
            ))
        }
    }

    fn first_id(state: &AppState) -> NoteId {
        state.store.notes[0].id
    }

    /// Relative luminance of a color, as WCAG 2 defines it (0 for black, 1 for white).
    fn luminance(color: Color32) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }

    #[test]
    fn the_file_manager_is_given_the_folder() {
        let folder = Path::new("notes folder");
        let command = file_manager_command(folder);
        let expected = if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        assert_eq!(command.get_program(), expected);
        assert_eq!(command.get_args().collect::<Vec<_>>(), [folder.as_os_str()]);
    }

    #[test]
    fn toolbar_text_is_readable_on_every_note_color() {
        for color in NoteColor::ALL {
            let (text, accent) = (luminance(toolbar_text(color)), luminance(color.accent()));
            let contrast = (text.max(accent) + 0.05) / (text.min(accent) + 0.05);
            // 4.5:1 is WCAG's AA level for normal text.
            assert!(contrast >= 4.5, "{color:?}: {contrast:.1}:1");
        }
    }

    #[test]
    fn closing_empty_note_deletes_it() {
        let mut state = state_with_notes(1);
        let id = first_id(&state);
        state.close_note(id);
        assert!(state.store.get(id).is_none());
        assert!(state.dirty_since.is_some());
    }

    #[test]
    fn closing_note_with_text_keeps_it_closed() {
        let mut state = state_with_notes(1);
        let id = first_id(&state);
        state
            .store
            .get_mut(id)
            .expect("exists")
            .text
            .push_str("keep");
        state.close_note(id);
        assert!(state.store.get(id).is_some_and(|note| !note.open));
    }

    #[test]
    fn open_windows_lists_open_notes_and_pins_spawn_rect() {
        let mut state = state_with_notes(2);
        let id = first_id(&state);
        state.store.notes[1].open = false;
        assert_eq!(state.open_windows().len(), 1);

        // Moving the window must not change the placement it was spawned with.
        state.store.get_mut(id).expect("exists").rect = Some(WindowRect {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
        });
        state.open_windows();
        assert_eq!(state.spawn_rects.get(&id), Some(&None));
    }

    #[test]
    fn deleting_for_good_needs_a_second_click() {
        let mut state = state_with_notes(1);
        let id = first_id(&state);
        let ctx = Context::default();
        state.apply_list_action(&ctx, ListAction::Trash(id));

        state.apply_list_action(&ctx, ListAction::Delete(id));
        assert_eq!(state.confirming, Some(Confirm::Delete(id)));
        assert_eq!(state.store.notes.len(), 1);
        state.apply_list_action(&ctx, ListAction::Delete(id));
        assert!(state.store.notes.is_empty());
        assert_eq!(state.confirming, None);
    }

    #[test]
    fn any_other_click_cancels_a_pending_delete() {
        let mut state = state_with_notes(1);
        let ctx = Context::default();
        state.apply_list_action(&ctx, ListAction::EmptyTrash);
        assert_eq!(state.confirming, Some(Confirm::EmptyTrash));
        state.apply_list_action(&ctx, ListAction::Show(ListView::Notes));
        assert_eq!(state.confirming, None);
    }

    #[test]
    fn undo_reopens_a_trashed_note() {
        let mut state = state_with_notes(1);
        let id = first_id(&state);
        let ctx = Context::default();
        state.apply_list_action(&ctx, ListAction::Trash(id));
        let note = state.store.get(id).expect("kept in the trash");
        assert!(note.trashed.is_some() && !note.open);

        state.apply_list_action(&ctx, ListAction::Undo);
        let note = state.store.get(id).expect("restored");
        assert!(note.trashed.is_none() && note.open);
        assert_eq!(state.undo, None);
    }

    #[test]
    fn restore_and_empty_trash() {
        let mut state = state_with_notes(3);
        let ids: Vec<NoteId> = state.store.notes.iter().map(|note| note.id).collect();
        let ctx = Context::default();
        for &id in &ids {
            state.apply_list_action(&ctx, ListAction::Trash(id));
        }
        state.apply_list_action(&ctx, ListAction::Restore(ids[0]));
        assert!(
            state
                .store
                .get(ids[0])
                .is_some_and(|note| note.trashed.is_none())
        );

        state.apply_list_action(&ctx, ListAction::EmptyTrash);
        state.apply_list_action(&ctx, ListAction::EmptyTrash);
        assert_eq!(state.store.notes.len(), 1);
        assert_eq!(state.store.trash_len(), 0);
    }

    #[test]
    fn reopening_closed_note_marks_it_open() {
        let mut state = state_with_notes(1);
        let id = first_id(&state);
        state.store.notes[0].open = false;
        state.apply_list_action(&Context::default(), ListAction::Open(id));
        assert!(state.store.get(id).is_some_and(|note| note.open));
    }

    #[test]
    fn save_now_writes_file_and_clears_dirty_flag() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        let mut state = state_with_notes(1);
        state.saver = Saver::spawn(path.clone(), || {}).expect("saver");
        state.mark_dirty();
        state.save_now();
        assert!(state.dirty_since.is_none());
        assert!(matches!(state.saver.finish(), Some(Ok(()))));
        assert_eq!(storage::load(&path).expect("load"), state.store);
    }

    #[test]
    fn new_errors_are_logged_once() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut state = state_with_notes(0);
        state.log = ErrorLog::beside(&dir.path().join("notes.json"));
        let disk_full = || Status::Error(String::from("Could not save notes: disk full"));

        state.set_status(disk_full());
        state.set_status(disk_full());
        state.set_status(Status::Info(String::from("Exported 2 notes")));
        state.set_status(disk_full());

        let log = std::fs::read_to_string(state.log.path()).expect("log");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2, "{log}");
        assert!(lines.iter().all(|line| line.ends_with("disk full")));
    }

    #[test]
    fn a_panic_saves_unsaved_notes_and_goes_on() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("notes.json");
        let mut state = state_with_notes(2);
        state.saver = Saver::spawn(path.clone(), || {}).expect("saver");
        state.mark_dirty();
        let expected = state.store.clone();
        let shared = Arc::new(RwLock::new(state));
        let saver = OnceLock::new();
        let _ = saver.set(CrashSaver(Arc::clone(&shared)));

        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
            save_on_panic(&saver, || {
                // As in a real crash, the panic happens while the state is locked.
                let _guard = lock(&shared);
                panic!("test crash");
            })
        }));

        assert!(outcome.is_err(), "the panic must go on after saving");
        assert_eq!(storage::load(&path).expect("saved"), expected);
        assert!(lock(&shared).dirty_since.is_none());
    }

    #[test]
    fn save_on_panic_returns_the_result_without_a_panic() {
        let saver = OnceLock::new();
        assert_eq!(save_on_panic(&saver, || 42), 42);
        // A panic before the app exists has nothing to save.
        let outcome = std::panic::catch_unwind(|| save_on_panic(&saver, || panic!("early")));
        assert!(outcome.is_err());
    }

    /// Run `maybe_save` every millisecond until `done` holds, failing after five seconds.
    fn poll_until(state: &mut AppState, done: impl Fn(&AppState) -> bool) {
        let ctx = Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(state) {
            assert!(
                Instant::now() < deadline,
                "the saver thread never reported back"
            );
            state.maybe_save(&ctx);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn failed_save_is_shown_and_cleared_by_the_next_success() {
        let dir = tempfile::tempdir().expect("temp dir");
        let blocked = dir.path().join("blocked");
        // A directory where the notes file should be makes the write fail.
        std::fs::create_dir(&blocked).expect("dir");
        let mut state = state_with_notes(1);

        state.saver = Saver::spawn(blocked, || {}).expect("saver");
        state.save_now();
        poll_until(&mut state, |state| state.status.is_some());

        state.saver = Saver::spawn(dir.path().join("notes.json"), || {}).expect("saver");
        state.save_now();
        poll_until(&mut state, |state| state.status.is_none());
    }

    #[test]
    fn notes_opened_while_hidden_start_hidden() {
        let mut state = state_with_notes(1);
        let visible = |state: &mut AppState| state.open_windows()[0].1.visible;
        assert_eq!(visible(&mut state), Some(true));

        let ctx = Context::default();
        state.set_windows_visible(&ctx, false);
        assert_eq!(visible(&mut state), Some(false));
        state.set_windows_visible(&ctx, true);
        assert_eq!(visible(&mut state), Some(true));
    }

    #[test]
    fn tray_new_note_creates_a_note_and_saves_it() {
        let mut state = state_with_notes(0);
        state.apply_tray_action(&Context::default(), TrayAction::NewNote);
        assert_eq!(state.store.notes.len(), 1);
        assert!(state.dirty_since.is_some());
    }

    /// The commands `action` sends to each window, applied the way eframe does while every
    /// window is hidden: through `run_logic`, with no frame drawn.
    fn tray_commands(
        state: &mut AppState,
        action: TrayAction,
    ) -> HashMap<ViewportId, Vec<ViewportCommand>> {
        let output = Context::default().run_logic(&egui::RawInput::default(), |ctx| {
            state.apply_tray_action(ctx, action);
        });
        output.viewport_commands.into_iter().collect()
    }

    #[test]
    fn tray_hides_and_shows_every_window() {
        let mut state = state_with_notes(1);
        state.open_windows();
        let note = note_viewport_id(first_id(&state));

        let hidden = tray_commands(&mut state, TrayAction::HideAll);
        for viewport in [ViewportId::ROOT, note] {
            assert_eq!(hidden[&viewport], [ViewportCommand::Visible(false)]);
        }
        let shown = tray_commands(&mut state, TrayAction::ShowAll);
        for viewport in [ViewportId::ROOT, note] {
            assert_eq!(
                shown[&viewport],
                [ViewportCommand::Visible(true), ViewportCommand::Focus]
            );
        }
    }

    /// The commands `follow_list_minimized` sends to each window.
    fn minimize_commands(
        state: &mut AppState,
        minimized: bool,
    ) -> HashMap<ViewportId, Vec<ViewportCommand>> {
        let output = Context::default().run_logic(&egui::RawInput::default(), |ctx| {
            state.follow_list_minimized(ctx, minimized);
        });
        output.viewport_commands.into_iter().collect()
    }

    #[test]
    fn minimizing_the_list_window_hides_only_it_in_the_tray() {
        let mut state = state_with_notes(1);
        state.open_windows();

        let commands = minimize_commands(&mut state, true);
        assert_eq!(commands.len(), 1, "note windows stay: {commands:?}");
        assert_eq!(
            commands[&ViewportId::ROOT],
            [ViewportCommand::Visible(false)]
        );
        assert_eq!(state.list_window, ListWindow::InTray);
        // Still minimized on the next frame: already in the tray, nothing more to send.
        assert!(minimize_commands(&mut state, true).is_empty());
    }

    #[test]
    fn showing_from_the_tray_restores_the_minimized_list_window() {
        let mut state = state_with_notes(0);
        minimize_commands(&mut state, true);

        let shown = tray_commands(&mut state, TrayAction::ShowAll);
        assert_eq!(
            shown[&ViewportId::ROOT],
            [
                ViewportCommand::Visible(true),
                ViewportCommand::Minimized(false),
                ViewportCommand::Focus
            ]
        );
        // Reported minimized while the restore is under way: it must not go back to the tray.
        assert!(minimize_commands(&mut state, true).is_empty());
        assert!(minimize_commands(&mut state, false).is_empty());
        assert_eq!(state.list_window, ListWindow::Shown);
        // Restored, so the next minimize goes to the tray again.
        assert_eq!(minimize_commands(&mut state, true).len(), 1);
    }

    #[test]
    fn tray_quit_closes_the_list_window() {
        let mut state = state_with_notes(0);
        let commands = tray_commands(&mut state, TrayAction::Quit);
        assert_eq!(commands[&ViewportId::ROOT], [ViewportCommand::Close]);
        assert!(state.quitting);
    }

    /// The commands `close_to_tray` sends to each window.
    fn close_commands(state: &mut AppState) -> HashMap<ViewportId, Vec<ViewportCommand>> {
        let output = Context::default().run_logic(&egui::RawInput::default(), |ctx| {
            state.close_to_tray(ctx);
        });
        output.viewport_commands.into_iter().collect()
    }

    #[test]
    fn closing_the_list_window_hides_every_window() {
        let mut state = state_with_notes(1);
        state.open_windows();
        let note = note_viewport_id(first_id(&state));

        let commands = close_commands(&mut state);
        assert_eq!(
            commands[&ViewportId::ROOT],
            [
                ViewportCommand::CancelClose,
                ViewportCommand::Visible(false)
            ]
        );
        assert_eq!(commands[&note], [ViewportCommand::Visible(false)]);
    }

    #[test]
    fn closing_after_tray_quit_exits() {
        let mut state = state_with_notes(0);
        state.quitting = true;
        assert!(close_commands(&mut state).is_empty());
    }

    #[test]
    fn gather_positions_cascade_from_origin() {
        let origin = egui::pos2(100.0, 50.0);
        assert_eq!(gather_position(origin, 0), origin + GATHER_STEP);
        assert_eq!(gather_position(origin, 2), origin + GATHER_STEP * 3.0);
    }

    #[test]
    fn icon_is_decoded_once_and_shared() {
        let icon = app_icon();
        assert!(icon.width > 0 && icon.height > 0);
        assert!(Arc::ptr_eq(&icon, &app_icon()));
    }

    /// GUI tests: drive the real widgets through `egui_kittest`, which finds widgets by their
    /// accessibility labels and simulates clicks and key presses without opening a window.
    mod gui {
        use egui::{Event, MouseWheelSource, MouseWheelUnit, Role, TouchPhase};
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT as _, Queryable as _};
        use tempfile::TempDir;

        use super::*;

        /// State saving into a throwaway folder, so autosave never touches real notes.
        ///
        /// The `TempDir` deletes the folder when dropped, so tests keep it alive alongside.
        fn temp_state(count: usize) -> (AppState, TempDir) {
            let dir = tempfile::tempdir().expect("temp dir");
            let mut state = state_with_notes(count);
            state.saver = Saver::spawn(dir.path().join("notes.json"), || {}).expect("saver");
            (state, dir)
        }

        /// A harness running one frame of the manager window per step.
        fn manager(state: AppState) -> Harness<'static, AppState> {
            Harness::new_ui_state(
                |ui, state: &mut AppState| {
                    state.handle_global_input(ui.ctx());
                    state.manager_ui(ui);
                },
                state,
            )
        }

        /// A harness running one frame of the window of the first note per step.
        fn note_window(state: AppState) -> Harness<'static, AppState> {
            let id = first_id(&state);
            Harness::new_ui_state(move |ui, state: &mut AppState| state.note_ui(ui, id), state)
        }

        fn first_note<'a>(harness: &'a Harness<'_, AppState>) -> &'a Note {
            &harness.state().store.notes[0]
        }

        /// The list window, switched to its settings view.
        fn settings(state: AppState) -> Harness<'static, AppState> {
            let mut harness = manager(state);
            harness.get_by_label("Settings").click();
            harness.run();
            harness
        }

        #[test]
        fn settings_show_the_version_and_notes_folder_then_go_back() {
            let (mut state, dir) = temp_state(0);
            state.data_path = dir.path().join("notes.json");
            let mut harness = settings(state);
            assert_eq!(harness.state().view, ListView::Settings);

            let version = format!("Tack {}", env!("CARGO_PKG_VERSION"));
            assert!(harness.query_by_label(&version).is_some());
            let folder = dir.path().display().to_string();
            assert!(harness.query_by_label(&folder).is_some());
            assert!(harness.query_by_label("Bold").is_some(), "shortcuts listed");

            harness.get_by_label("Settings").click();
            harness.run();
            assert_eq!(harness.state().view, ListView::Notes);
        }

        #[test]
        fn start_with_computer_checkbox_writes_the_startup_entry() {
            let (mut state, _dir) = temp_state(0);
            let (autostart, _guard) = Autostart::for_tests("checkbox");
            state.autostart = Some(autostart);
            let mut harness = settings(state);

            harness.get_by_label("Start with computer").click();
            harness.run();

            let state = harness.state();
            assert!(state.starts_with_computer);
            let exe = autostart::current_exe().expect("exe");
            let autostart = state.autostart.as_ref().expect("set above");
            assert!(autostart.refresh(&exe).expect("read entry"));
        }

        #[test]
        fn check_for_updates_shows_a_newer_release_until_turned_off() {
            let (state, _dir) = temp_state(0);
            let mut harness = settings(state);

            harness.get_by_label("Check for updates").click();
            // One frame, not `run`: the check's answer can arrive at any moment and asks for
            // more frames, which `run` (waiting for the UI to settle) would count as a failure.
            harness.step();
            assert!(harness.state().store.check_updates);
            assert!(
                harness.state().dirty_since.is_some(),
                "the setting is saved"
            );
            // The check runs on its own thread; each frame looks for its result.
            let deadline = Instant::now() + Duration::from_secs(5);
            while harness.query_by_label("Download").is_none() {
                assert!(Instant::now() < deadline, "no update shown");
                harness.step();
            }
            assert!(
                harness
                    .query_by_label("Tack 99.0.0 is available.")
                    .is_some()
            );

            harness.get_by_label("Check for updates").click();
            harness.run();
            let state = harness.state();
            assert!(!state.store.check_updates);
            assert!(state.update_checker.is_none() && state.available_update.is_none());
            assert!(harness.query_by_label("Download").is_none());
        }

        #[test]
        fn start_with_computer_is_hidden_without_a_startup_entry() {
            let (state, _dir) = temp_state(0);
            let harness = settings(state);
            assert!(harness.query_by_label("Start with computer").is_none());
        }

        #[test]
        fn new_note_button_creates_a_note() {
            let (state, _dir) = temp_state(0);
            let mut harness = manager(state);
            harness.get_by_label("+ New note").click();
            harness.run();
            assert_eq!(harness.state().store.notes.len(), 1);
        }

        #[test]
        fn ctrl_n_creates_a_note() {
            let (state, _dir) = temp_state(0);
            let mut harness = manager(state);
            harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
            harness.run();
            assert_eq!(harness.state().store.notes.len(), 1);
        }

        #[test]
        fn delete_moves_to_trash_and_undo_brings_it_back() {
            let (mut state, _dir) = temp_state(1);
            state.store.notes[0].text = String::from("Groceries");
            let mut harness = manager(state);
            harness.get_by_label("Delete").click();
            harness.run();
            assert!(harness.query_by_label("Groceries").is_none());
            assert!(harness.query_by_label("Trash (1)").is_some());

            harness.get_by_label("Undo").click();
            harness.run();
            assert!(harness.query_by_label("Groceries").is_some());
            assert!(harness.query_by_label("Undo").is_none());
        }

        #[test]
        fn restoring_a_backup_replaces_the_notes_after_confirming() {
            let (mut state, dir) = temp_state(0);
            state.data_path = dir.path().join("notes.json");
            let mut old = NoteStore::default();
            let id = old.create_note();
            old.get_mut(id).expect("just created").text = String::from("From backup");
            storage::save(&state.data_path, &old).expect("save");
            backup::back_up_daily(&state.data_path, "2026-12-01").expect("backup");
            state.store.create_note();
            let mut harness = manager(state);

            harness.get_by_label("Trash (0)").click();
            harness.run();
            assert!(harness.query_by_label("Backup date").is_some());
            harness.get_by_label("Restore").click();
            harness.run();
            harness.get_by_label("Confirm").click();
            harness.run();

            let notes = &harness.state().store.notes;
            assert_eq!(notes.len(), 1);
            assert_eq!(notes[0].text, "From backup");
            assert!(matches!(harness.state().status, Some(Status::Info(_))));
        }

        #[test]
        fn trash_view_restores_and_deletes_for_good() {
            let (mut state, _dir) = temp_state(2);
            state.store.notes[0].text = String::from("Keep");
            state.store.notes[1].text = String::from("Drop");
            for (index, seconds) in [(0, 1), (1, 2)] {
                let id = state.store.notes[index].id;
                state.store.trash(id, Timestamp::from_secs(seconds));
            }
            let mut harness = manager(state);
            harness.get_by_label("Trash (2)").click();
            harness.run();
            assert!(harness.query_by_label("Keep").is_some());

            // Rows are newest trashed first, and "Drop" was trashed last.
            harness
                .get_all_by_label("Restore")
                .nth(1)
                .expect("two rows")
                .click();
            harness.run();
            harness.get_by_label("Delete").click();
            harness.run();
            harness.get_by_label("Confirm").click();
            harness.run();

            let notes = &harness.state().store.notes;
            assert_eq!(notes.len(), 1);
            assert!(notes[0].text == "Keep" && notes[0].trashed.is_none());
            assert!(harness.query_by_label("The trash is empty.").is_some());
        }

        #[test]
        fn clicking_a_closed_note_reopens_it() {
            let (mut state, _dir) = temp_state(1);
            state.store.notes[0].open = false;
            let mut harness = manager(state);
            harness.get_by_label("Untitled note").click();
            harness.run();
            assert!(first_note(&harness).open);
        }

        /// The labels of the focused widgets (at most one).
        fn focused(harness: &Harness<'_, AppState>) -> Vec<String> {
            harness
                .root()
                .children_recursive()
                .filter(|node| node.accesskit_node().is_focused())
                .filter_map(|node| node.accesskit_node().label())
                .collect()
        }

        /// The list window with closed notes titled `titles`, listed by title.
        fn titled(titles: &[&str]) -> (Harness<'static, AppState>, TempDir) {
            let (mut state, dir) = temp_state(titles.len());
            state.store.sort = NoteSort::Title;
            for (note, title) in state.store.notes.iter_mut().zip(titles) {
                note.text = (*title).to_owned();
                note.open = false;
            }
            (manager(state), dir)
        }

        fn trashed(harness: &Harness<'_, AppState>, title: &str) -> bool {
            let store = &harness.state().store;
            store
                .notes
                .iter()
                .any(|note| note.text == title && note.trashed.is_some())
        }

        #[test]
        fn the_list_works_from_the_keyboard_alone() {
            let (mut harness, _dir) = titled(&["Alpha", "Beta", "Gamma"]);
            harness.get_by_label("Search notes").focus();
            harness.run();
            harness.key_press(Key::ArrowDown);
            harness.run();
            assert_eq!(focused(&harness), ["Alpha"], "Down leaves the search box");

            harness.key_press(Key::ArrowDown);
            harness.run();
            assert_eq!(focused(&harness), ["Beta"]);

            harness.key_press(Key::Enter);
            harness.run();
            assert!(
                harness
                    .state()
                    .store
                    .notes
                    .iter()
                    .any(|n| n.text == "Beta" && n.open)
            );

            // Delete moves the note to the trash and focus to the row that takes its place.
            harness.key_press(Key::Delete);
            harness.run();
            assert!(trashed(&harness, "Beta"));
            assert_eq!(focused(&harness), ["Gamma"]);
            // At the end of the list, focus goes up instead.
            harness.key_press(Key::Delete);
            harness.run();
            assert!(trashed(&harness, "Gamma"));
            assert_eq!(focused(&harness), ["Alpha"]);
        }

        /// The harness also checks after each `run`; checking by hand here makes sure every
        /// view is drawn with all its controls, drop-downs and menus open included.
        #[test]
        fn every_control_in_every_window_has_an_accessible_name() {
            let (mut state, _dir) = temp_state(3);
            let ids: Vec<_> = state.store.notes.iter().map(|note| note.id).collect();
            state.store.notes[0].starred = true;
            state.store.trash(ids[2], Timestamp::now());
            state.undo = Some(TrashedNote {
                id: ids[2],
                was_open: true,
            });
            state.status = Some(Status::Error(String::from("A message")));
            state.available_update = Some(Release {
                version: "99.0.0".parse().expect("version"),
                url: String::from("https://github.com/BrandonG2001/tack/releases/tag/v99.0.0"),
            });
            let (autostart, _guard) = Autostart::for_tests("accessibility");
            state.autostart = Some(autostart);
            state.backups = vec![Backup {
                date: String::from("2026-12-01"),
                path: PathBuf::new(),
            }];
            let mut harness = manager(state);
            for (view, drop_down) in [
                (ListView::Notes, Some("Sort notes")),
                (ListView::Notes, Some("Theme")),
                (ListView::Trash, Some("Backup date")),
                (ListView::Settings, None),
            ] {
                harness.state_mut().view = view;
                harness.run();
                harness.check_accessibility();
                if let Some(drop_down) = drop_down {
                    harness.get_by_label(drop_down).click();
                    harness.run();
                    harness.check_accessibility();
                    // Escape closes the drop-down only, not the view.
                    harness.key_press(Key::Escape);
                    harness.run();
                    assert_eq!(harness.state().view, view, "{drop_down}");
                }
            }

            let (state, _dir) = temp_state(1);
            let mut note = note_window(state);
            note.run();
            note.check_accessibility();
            note.get_by_label("Color").click();
            note.run();
            note.check_accessibility();
        }

        #[test]
        fn the_list_scrolls_to_the_note_the_keyboard_reaches() {
            let titles: Vec<String> = (0..60).map(|n| format!("Note {n:02}")).collect();
            let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
            let (mut harness, _dir) = titled(&titles);
            harness.get_by_label("Note 00").focus();
            harness.run();
            for _ in 1..titles.len() {
                harness.key_press(Key::ArrowDown);
                harness.run();
            }
            assert_eq!(focused(&harness), ["Note 59"]);
            let row = harness.get_by_label("Note 59").rect();
            let window = harness.ctx.content_rect();
            assert!(window.contains_rect(row), "{row:?} outside {window:?}");
        }

        #[test]
        fn escape_leaves_trash_and_settings() {
            let (mut harness, _dir) = titled(&["Alpha"]);
            for view in ["Settings", "Trash (0)"] {
                harness.get_by_label(view).click();
                harness.run();
                assert_ne!(harness.state().view, ListView::Notes, "{view}");
                harness.key_press(Key::Escape);
                harness.run();
                assert_eq!(harness.state().view, ListView::Notes, "{view}");
            }
        }

        #[test]
        fn search_filters_the_list() {
            let (mut state, _dir) = temp_state(2);
            state.store.notes[0].text = String::from("Groceries");
            state.store.notes[1].text = String::from("Work plan");
            let mut harness = manager(state);
            harness.get_by_label("Search notes").focus();
            harness.get_by_label("Search notes").type_text("WORK");
            harness.run();
            assert!(harness.query_by_label("Groceries").is_none());
            assert!(harness.query_by_label("Work plan").is_some());

            harness.get_by_label("Search notes").type_text("zzz");
            harness.run();
            assert!(harness.query_by_label("No matching notes.").is_some());
        }

        /// A dropped file held in memory, standing in for one dragged from the file manager.
        #[derive(Debug)]
        struct MemoryFile {
            path: PathBuf,
            bytes: Vec<u8>,
        }

        impl egui::DroppedFile for MemoryFile {
            fn path(&self) -> &Path {
                &self.path
            }

            fn bytes(&self) -> Result<Vec<u8>, String> {
                Ok(self.bytes.clone())
            }
        }

        #[test]
        fn dropped_markdown_files_become_notes() {
            let (state, _dir) = temp_state(0);
            let mut harness = manager(state);
            // While files hover, egui keeps repainting, so step once instead of `run`.
            harness
                .input_mut()
                .hovered_files
                .push(egui::HoveredFile::default());
            harness.step();
            assert!(
                harness
                    .query_by_label("Drop Markdown or text files to import them as notes.")
                    .is_some()
            );
            harness.input_mut().hovered_files.clear();

            for (name, bytes) in [("Plan.md", "# Plan\n- [ ] call"), ("photo.png", "")] {
                let file = MemoryFile {
                    path: PathBuf::from(name),
                    bytes: bytes.as_bytes().to_vec(),
                };
                harness.input_mut().dropped_files.push(Arc::new(file));
            }
            harness.run();

            let state = harness.state();
            assert_eq!(state.store.notes.len(), 1);
            assert_eq!(state.store.notes[0].text, "# Plan\n[ ] call");
            assert!(matches!(
                &state.status,
                Some(Status::Error(message)) if message.contains("photo.png")
            ));
            assert!(harness.query_by_label("Plan").is_some());
        }

        #[test]
        fn export_button_writes_markdown_and_reports_the_folder() {
            let (mut state, dir) = temp_state(2);
            state.store.notes[0].text = String::from("Groceries\n\u{2022} milk");
            state.store.notes[1].text = String::from("Work");
            state.export_parent = dir.path().to_path_buf();
            let mut harness = manager(state);
            harness.get_by_label("Export").click();
            harness.run();

            let folder = dir.path().join("Tack export");
            let groceries = std::fs::read_to_string(folder.join("Groceries.md")).expect("file");
            assert_eq!(groceries, "Groceries\n- milk");
            let message = format!("Exported 2 notes to {}", folder.display());
            assert_eq!(harness.state().status, Some(Status::Info(message.clone())));
            assert!(harness.query_by_label(&message).is_some());
        }

        #[test]
        fn export_is_disabled_without_notes() {
            let (state, _dir) = temp_state(0);
            let harness = manager(state);
            assert!(
                harness
                    .get_by_label("Export")
                    .accesskit_node()
                    .is_disabled()
            );
        }

        #[test]
        fn theme_picker_switches_theme() {
            let (state, _dir) = temp_state(0);
            let mut harness = manager(state);
            harness.get_by_label("Theme").click();
            harness.run();
            harness.get_by_label("Light").click();
            harness.run();
            assert_eq!(harness.state().store.theme, AppTheme::Light);
            assert_eq!(harness.ctx.theme(), egui::Theme::Light);
        }

        #[test]
        fn ctrl_scroll_zooms_and_is_saved() {
            let (state, _dir) = temp_state(0);
            let mut harness = manager(state);
            harness.event(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: Modifiers::COMMAND,
            });
            harness.run();
            let zoom = harness.state().store.zoom;
            assert!(zoom > 1.0, "zoom was {zoom}");
            assert!(harness.state().dirty_since.is_some());
        }

        #[test]
        fn zoom_is_clamped_to_range() {
            let (state, _dir) = temp_state(0);
            let mut harness = manager(state);
            harness.event(Event::Zoom(100.0));
            harness.run();
            assert!((harness.state().store.zoom - ZOOM_RANGE.end()).abs() < f32::EPSILON);
        }

        #[test]
        fn toolbar_bold_inserts_markers() {
            let (state, _dir) = temp_state(1);
            let mut harness = note_window(state);
            harness.get_by_label("B").click();
            harness.run();
            assert_eq!(first_note(&harness).text, "****");
        }

        #[test]
        fn toolbar_checklist_starts_a_task() {
            let (state, _dir) = temp_state(1);
            let mut harness = note_window(state);
            harness.get_by_label("[ ]").click();
            harness.run();
            assert_eq!(first_note(&harness).text, "[ ] ");
        }

        /// Click the editor `offset` points from its top-left corner while holding `modifiers`.
        ///
        /// # Returns
        ///
        /// The URLs the click asked egui to open.
        fn click_editor(
            harness: &mut Harness<'_, AppState>,
            offset: Vec2,
            modifiers: Modifiers,
        ) -> Vec<String> {
            let position = harness.get_by_label("Note text").rect().min + offset;
            // The modifier keys stay held for the whole click, as they would be by hand.
            harness.event(Event::ModifiersChanged(modifiers));
            harness.event(Event::PointerMoved(position));
            let mut opened = Vec::new();
            for pressed in [true, false] {
                harness.event(Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                });
                harness.step();
                opened.extend(harness.output().platform_output.commands.iter().filter_map(
                    |command| match command {
                        egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
                        _ => None,
                    },
                ));
            }
            harness.event(Event::ModifiersChanged(Modifiers::NONE));
            harness.run();
            opened
        }

        #[test]
        fn clicking_a_checkbox_toggles_it() {
            let (mut state, _dir) = temp_state(1);
            state.store.notes[0].text = String::from("[ ] milk");
            let mut harness = note_window(state);
            // The box is the first thing on the first line of the editor.
            click_editor(&mut harness, egui::vec2(4.0, 8.0), Modifiers::NONE);
            assert_eq!(first_note(&harness).text, "[x] milk");
        }

        #[test]
        fn ctrl_click_opens_links_and_plain_click_does_not() {
            let (mut state, _dir) = temp_state(1);
            state.store.notes[0].text = String::from("https://example.com/page");
            let mut harness = note_window(state);
            let on_link = egui::vec2(30.0, 8.0);
            assert!(click_editor(&mut harness, on_link, Modifiers::NONE).is_empty());
            assert_eq!(
                click_editor(&mut harness, on_link, Modifiers::COMMAND),
                vec![String::from("https://example.com/page")]
            );
        }

        #[test]
        fn toolbar_fits_the_smallest_note_window() {
            let (state, _dir) = temp_state(1);
            let id = first_id(&state);
            let harness = Harness::builder()
                .with_size(MIN_NOTE_SIZE)
                .build_ui_state(move |ui, state: &mut AppState| state.note_ui(ui, id), state);
            let toolbar_end = harness.get_by_label("Color").rect().max.x;
            assert!(
                toolbar_end <= MIN_NOTE_SIZE[0],
                "toolbar ends at {toolbar_end}"
            );
        }

        #[test]
        fn toolbar_pin_keeps_note_on_top() {
            let (state, _dir) = temp_state(1);
            let mut harness = note_window(state);
            harness.get_by_label("Pin").click();
            harness.run();
            assert!(first_note(&harness).always_on_top);
        }

        #[test]
        fn toolbar_color_menu_recolors_note() {
            let (state, _dir) = temp_state(1);
            let mut harness = note_window(state);
            harness.get_by_label("Color").click();
            harness.run();
            harness.get_by_label("Green").click();
            harness.run();
            assert_eq!(first_note(&harness).color, NoteColor::Green);
        }

        #[test]
        fn typing_edits_the_note() {
            let (mut state, _dir) = temp_state(1);
            state.store.notes[0].modified = None;
            let mut harness = note_window(state);
            let editor = harness.get_by_role(Role::MultilineTextInput);
            editor.focus();
            editor.type_text("milk");
            harness.run();
            assert_eq!(first_note(&harness).text, "milk");
            assert!(first_note(&harness).modified.is_some());
        }

        #[test]
        fn a_note_window_takes_the_caret_when_focused_and_lets_go_when_left() {
            let (state, _dir) = temp_state(1);
            let mut harness = note_window(state);
            let editor_has_focus = |harness: &Harness<'_, AppState>| {
                harness
                    .get_by_role(Role::MultilineTextInput)
                    .accesskit_node()
                    .is_focused()
            };
            // `ViewportInfo::focused` is what the OS reports for the window; the harness
            // reports nothing (`None`) unless a test sets it.
            let set_window_focus = |harness: &mut Harness<'_, AppState>, focused| {
                harness
                    .input_mut()
                    .viewports
                    .entry(ViewportId::ROOT)
                    .or_default()
                    .focused = Some(focused);
                harness.run();
            };

            set_window_focus(&mut harness, true);
            assert!(
                editor_has_focus(&harness),
                "focusing the window puts the caret in it"
            );
            set_window_focus(&mut harness, false);
            assert!(
                !editor_has_focus(&harness),
                "a blinking caret in a left note repaints it"
            );
        }

        #[test]
        fn star_button_lists_the_note_first() {
            let (mut state, _dir) = temp_state(2);
            state.store.sort = NoteSort::Created;
            state.store.notes[0].text = String::from("First");
            state.store.notes[1].text = String::from("Second");
            let mut harness = manager(state);
            let row_top = |harness: &Harness<'_, AppState>, label: &str| {
                harness.get_by_label(label).rect().min.y
            };
            assert!(row_top(&harness, "First") < row_top(&harness, "Second"));

            // Each row has a Star button; the second one belongs to "Second".
            harness
                .get_all_by_label("Star")
                .nth(1)
                .expect("two rows")
                .click();
            harness.run();

            assert!(harness.state().store.notes[1].starred);
            assert!(harness.state().dirty_since.is_some());
            assert!(row_top(&harness, "Second") < row_top(&harness, "First"));
        }

        #[test]
        fn sort_picker_changes_and_saves_the_order() {
            let (state, _dir) = temp_state(1);
            let mut harness = manager(state);
            harness.get_by_label("Sort notes").click();
            harness.run();
            harness.get_by_label("Title").click();
            harness.run();
            assert_eq!(harness.state().store.sort, NoteSort::Title);
            assert!(harness.state().dirty_since.is_some());
        }
    }

    #[test]
    fn note_builder_uses_saved_rect() {
        let mut state = state_with_notes(1);
        let rect = WindowRect {
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0,
        };
        state.store.notes[0].always_on_top = true;
        let builder = note_builder(&state.store.notes[0], Some(rect));
        assert_eq!(builder.position, Some(egui::pos2(10.0, 20.0)));
        assert_eq!(builder.inner_size, Some(egui::vec2(300.0, 200.0)));
        assert_eq!(builder.window_level, Some(WindowLevel::AlwaysOnTop));
    }
}
