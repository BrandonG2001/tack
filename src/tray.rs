//! The system tray icon and its menu: new note, show or hide all notes, quit.
//!
//! The tray reports clicks from its own thread (Linux) or from the window message loop
//! (Windows). Both only queue a [`TrayAction`] and wake the app, which applies it in
//! `App::logic`: that runs even while every window is hidden.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{Context, IconData};
use thiserror::Error;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Something the user asked for from the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Create a note, showing the windows first if they are hidden.
    NewNote,
    /// Show the list window and every open note, and bring them to the front.
    ShowAll,
    /// Hide the list window and every open note.
    HideAll,
    /// Save and exit.
    Quit,
}

/// Errors that can occur while creating the tray icon.
#[derive(Debug, Error)]
pub enum TrayError {
    /// The app icon could not be converted for the tray.
    #[error("invalid tray icon image: {0}")]
    Icon(#[from] tray_icon::BadIcon),
    /// The tray menu could not be built.
    #[error("could not build the tray menu: {0}")]
    Menu(#[from] tray_icon::menu::Error),
    /// The operating system refused the tray icon, e.g. no tray is running.
    #[error("could not create the tray icon: {0}")]
    Tray(#[from] tray_icon::Error),
}

/// A live tray icon. It disappears from the tray when this value is dropped.
pub struct Tray {
    /// Kept only so the icon stays in the tray.
    _icon: TrayIcon,
    /// Actions queued by tray clicks, oldest first.
    actions: Receiver<TrayAction>,
}

impl std::fmt::Debug for Tray {
    // `TrayIcon` does not implement `Debug`, so describe the tray without it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Tray").finish_non_exhaustive()
    }
}

/// Menu entries in display order, with what each does.
const MENU: [(&str, TrayAction); 4] = [
    ("New note", TrayAction::NewNote),
    ("Show notes", TrayAction::ShowAll),
    ("Hide notes", TrayAction::HideAll),
    ("Quit", TrayAction::Quit),
];

/// The action of the menu entry with `id`, given each entry's id and action.
fn action_for(entries: &[(MenuId, TrayAction)], id: &MenuId) -> Option<TrayAction> {
    entries
        .iter()
        .find(|(entry, _)| entry == id)
        .map(|&(_, action)| action)
}

impl Tray {
    /// Put the app icon in the system tray.
    ///
    /// # Arguments
    ///
    /// * `ctx` - Woken whenever a tray action is queued, so it is applied right away
    /// * `icon` - The app icon
    ///
    /// # Errors
    ///
    /// Returns a [`TrayError`] if the icon, the menu or the tray icon cannot be created.
    pub fn new(ctx: &Context, icon: &IconData) -> Result<Self, TrayError> {
        let items = MENU.map(|(label, _)| MenuItem::new(label, true, None));
        let [new_note, show, hide, quit] = &items;
        let menu = Menu::with_items(&[
            new_note,
            &PredefinedMenuItem::separator(),
            show,
            hide,
            &PredefinedMenuItem::separator(),
            quit,
        ])?;
        let entries: Vec<(MenuId, TrayAction)> = items
            .iter()
            .zip(MENU)
            .map(|(item, (_, action))| (item.id().clone(), action))
            .collect();

        // The handlers may run on another thread: they get their own channel sender and
        // `Context` (both cheap handles that are safe to use from any thread).
        let (sender, actions) = mpsc::channel();
        let queue = {
            let ctx = ctx.clone();
            move |action: TrayAction| {
                // Fails only once the app is shutting down, when nobody needs the action.
                let _ = sender.send(action);
                ctx.request_repaint();
            }
        };
        let queue = Arc::new(queue);
        let menu_queue = Arc::clone(&queue);
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(action) = action_for(&entries, &event.id) {
                menu_queue(action);
            }
        })));
        // A left click on the icon itself brings the notes back.
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                queue(TrayAction::ShowAll);
            }
        }));

        let icon = Icon::from_rgba(icon.rgba.clone(), icon.width, icon.height)?;
        let tray = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip("Tack")
            .with_menu(Box::new(menu))
            .build()?;
        Ok(Self {
            _icon: tray,
            actions,
        })
    }

    /// Actions queued by tray clicks since the last call, oldest first.
    pub fn actions(&self) -> impl Iterator<Item = TrayAction> + '_ {
        self.actions.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_map_to_their_actions() {
        let entries = vec![
            (MenuId::new("a"), TrayAction::NewNote),
            (MenuId::new("b"), TrayAction::Quit),
        ];
        assert_eq!(
            action_for(&entries, &MenuId::new("b")),
            Some(TrayAction::Quit)
        );
        assert_eq!(action_for(&entries, &MenuId::new("c")), None);
    }

    #[test]
    fn menu_lists_every_action_once() {
        for action in [
            TrayAction::NewNote,
            TrayAction::ShowAll,
            TrayAction::HideAll,
            TrayAction::Quit,
        ] {
            assert_eq!(MENU.iter().filter(|(_, entry)| *entry == action).count(), 1);
        }
    }
}
