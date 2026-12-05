//! Starting Tack when the user signs in ("start with the computer").
//!
//! * Windows: a value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//! * Linux: an XDG autostart file, `~/.config/autostart/tack.desktop`, which every major
//!   desktop (GNOME, KDE, Xfce, Cinnamon, ...) reads.
//!
//! Either entry runs Tack with [`HIDDEN_ARG`], so it starts in the tray. The entry itself is
//! the setting: nothing about it is stored in the notes file.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Command-line argument that starts Tack with every window hidden in the tray.
pub const HIDDEN_ARG: &str = "--hidden";

/// Errors that can occur while reading or changing the startup entry.
#[derive(Debug, Error)]
pub enum AutostartError {
    /// The registry value or file could not be read or written.
    #[error("could not update the startup entry {location}: {source}")]
    Io {
        /// Registry value or file path of the entry.
        location: String,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// The entry must name the app's path as text, which this path cannot be written as.
    #[error("the app's path is not valid Unicode: {}", .0.display())]
    NonUnicodePath(PathBuf),
    /// Linux only: no configuration folder (`$XDG_CONFIG_HOME` or `~/.config`) was found.
    #[error("no configuration folder was found for the startup entry")]
    NoConfigDir,
    /// The path of the running executable could not be found.
    #[error("could not find the app's own path: {0}")]
    UnknownExe(#[source] io::Error),
}

/// Path of the running Tack executable, for [`Autostart::set_enabled`] and
/// [`Autostart::refresh`].
///
/// # Errors
///
/// Returns [`AutostartError::UnknownExe`] if the operating system cannot tell.
pub fn current_exe() -> Result<PathBuf, AutostartError> {
    launcher_path(std::env::var_os("APPIMAGE"), std::env::current_exe)
}

/// The file that starts Tack: the AppImage if it runs from one, otherwise the executable.
///
/// Inside an AppImage the executable runs from a temporary mount that is gone once Tack exits,
/// so a startup entry must name the AppImage file, which its runtime puts in `APPIMAGE`.
///
/// # Arguments
///
/// * `appimage` - The value of `APPIMAGE`, if set
/// * `executable` - Finds the running executable (`std::env::current_exe`)
fn launcher_path(
    appimage: Option<OsString>,
    executable: impl FnOnce() -> io::Result<PathBuf>,
) -> Result<PathBuf, AutostartError> {
    match appimage.filter(|path| !path.is_empty()) {
        Some(path) => Ok(PathBuf::from(path)),
        None => executable().map_err(AutostartError::UnknownExe),
    }
}

/// The current user's startup entry for Tack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autostart {
    entry: platform::Entry,
}

impl Autostart {
    /// The startup entry of the signed-in user.
    ///
    /// # Errors
    ///
    /// Returns [`AutostartError::NoConfigDir`] on Linux if there is no configuration folder.
    pub fn for_current_user() -> Result<Self, AutostartError> {
        platform::Entry::for_current_user().map(|entry| Self { entry })
    }

    /// Turn starting with the computer on or off.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether Tack should start when the user signs in
    /// * `exe` - Path of the Tack executable that the entry should run
    ///
    /// # Errors
    ///
    /// Returns [`AutostartError::Io`] if the entry cannot be changed, or
    /// [`AutostartError::NonUnicodePath`] if `exe` cannot be written into it.
    pub fn set_enabled(&self, enabled: bool, exe: &Path) -> Result<(), AutostartError> {
        if enabled {
            let current = self.entry.read()?;
            self.point_at(exe, current.as_deref())
        } else {
            self.entry.remove()
        }
    }

    /// Whether the entry exists, first pointing an existing one at `exe`: the app may have
    /// been moved (e.g. a portable copy) since the entry was made.
    ///
    /// # Arguments
    ///
    /// * `exe` - Path of the running Tack executable
    ///
    /// # Returns
    ///
    /// `true` if Tack starts with the computer.
    ///
    /// # Errors
    ///
    /// As for [`Self::set_enabled`].
    pub fn refresh(&self, exe: &Path) -> Result<bool, AutostartError> {
        let Some(current) = self.entry.read()? else {
            return Ok(false);
        };
        self.point_at(exe, Some(&current))?;
        Ok(true)
    }

    /// An entry in a throwaway place, for tests in other modules; it is removed when the
    /// returned guard is dropped.
    #[cfg(test)]
    pub(crate) fn for_tests(name: &str) -> (Self, TestGuard) {
        let (entry, guard) = platform::test_entry(name);
        (Self { entry }, guard)
    }

    /// Write the entry for `exe`, unless `current` (its present contents) already matches.
    fn point_at(&self, exe: &Path, current: Option<&str>) -> Result<(), AutostartError> {
        let wanted = platform::contents(exe)?;
        if current == Some(wanted.as_str()) {
            return Ok(());
        }
        self.entry.write(&wanted)
    }
}

/// Keeps a test's entry alive; removes it when dropped.
#[cfg(all(test, windows))]
pub(crate) type TestGuard = platform::TestGuard;
/// Keeps a test's entry alive; removes it when dropped.
#[cfg(all(test, not(windows)))]
pub(crate) type TestGuard = tempfile::TempDir;

/// `path` as text, which startup entries require.
fn utf8(path: &Path) -> Result<&str, AutostartError> {
    path.to_str()
        .ok_or_else(|| AutostartError::NonUnicodePath(path.to_path_buf()))
}

/// Whether `error` only means the entry does not exist.
fn is_not_found(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

/// Windows: the entry is a string value in the registry's per-user `Run` key.
#[cfg(windows)]
mod platform {
    use std::io;
    use std::path::Path;

    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

    use super::{AutostartError, HIDDEN_ARG, is_not_found, utf8};

    /// Key whose values Windows runs when the user signs in.
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    /// Name of Tack's value in [`RUN_KEY`].
    const VALUE_NAME: &str = "Tack";

    /// A registry key (under `HKEY_CURRENT_USER`) holding Tack's startup value.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Entry {
        key: String,
    }

    impl Entry {
        /// The real `Run` key. It never fails on Windows.
        pub(super) fn for_current_user() -> Result<Self, AutostartError> {
            Ok(Self {
                key: RUN_KEY.to_owned(),
            })
        }

        /// Wrap a registry error with the value's location.
        fn error(&self, source: io::Error) -> AutostartError {
            AutostartError::Io {
                location: format!(r"HKCU\{}\{VALUE_NAME}", self.key),
                source,
            }
        }

        /// The command stored in the value, or `None` if there is none.
        pub(super) fn read(&self) -> Result<Option<String>, AutostartError> {
            let value = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey(&self.key)
                .and_then(|key| key.get_value::<String, _>(VALUE_NAME));
            match value {
                Ok(command) => Ok(Some(command)),
                Err(error) if is_not_found(&error) => Ok(None),
                Err(error) => Err(self.error(error)),
            }
        }

        /// Store `command` in the value, creating the key if needed.
        pub(super) fn write(&self, command: &str) -> Result<(), AutostartError> {
            // `create_subkey` opens the key if it exists and also reports which happened.
            RegKey::predef(HKEY_CURRENT_USER)
                .create_subkey(&self.key)
                .and_then(|(key, _)| key.set_value(VALUE_NAME, &command))
                .map_err(|error| self.error(error))
        }

        /// Delete the value; a missing one is not an error.
        pub(super) fn remove(&self) -> Result<(), AutostartError> {
            let removed = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(&self.key, KEY_SET_VALUE)
                .and_then(|key| key.delete_value(VALUE_NAME));
            match removed {
                Err(error) if !is_not_found(&error) => Err(self.error(error)),
                _ => Ok(()),
            }
        }
    }

    /// The command Windows runs: the quoted path (it may contain spaces) and [`HIDDEN_ARG`].
    /// Windows paths cannot contain `"`, so no escaping is needed.
    pub(super) fn contents(exe: &Path) -> Result<String, AutostartError> {
        Ok(format!("\"{}\" {HIDDEN_ARG}", utf8(exe)?))
    }

    /// Deletes a test's registry key when dropped, like `tempfile::TempDir` for folders.
    #[cfg(test)]
    pub(crate) struct TestGuard(String);

    #[cfg(test)]
    impl Drop for TestGuard {
        fn drop(&mut self) {
            // Best effort: a leftover key is harmless and named after the test.
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.0);
        }
    }

    /// An entry in a throwaway key, so tests never touch the real `Run` key.
    #[cfg(test)]
    pub(super) fn test_entry(name: &str) -> (Entry, TestGuard) {
        let key = format!(r"Software\tack-test-{}-{name}", std::process::id());
        (Entry { key: key.clone() }, TestGuard(key))
    }
}

/// Linux (and other XDG desktops): the entry is a `.desktop` file in the autostart folder.
#[cfg(not(windows))]
mod platform {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{AutostartError, HIDDEN_ARG, is_not_found, utf8};

    /// An autostart `.desktop` file.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Entry {
        path: PathBuf,
    }

    impl Entry {
        /// `~/.config/autostart/tack.desktop` (or under `$XDG_CONFIG_HOME`).
        pub(super) fn for_current_user() -> Result<Self, AutostartError> {
            let config = dirs::config_dir().ok_or(AutostartError::NoConfigDir)?;
            Ok(Self {
                path: config.join("autostart").join("tack.desktop"),
            })
        }

        /// Wrap a file error with the file's path.
        fn error(&self, source: std::io::Error) -> AutostartError {
            AutostartError::Io {
                location: self.path.display().to_string(),
                source,
            }
        }

        /// The file's contents, or `None` if it does not exist.
        pub(super) fn read(&self) -> Result<Option<String>, AutostartError> {
            match fs::read_to_string(&self.path) {
                Ok(contents) => Ok(Some(contents)),
                Err(error) if is_not_found(&error) => Ok(None),
                Err(error) => Err(self.error(error)),
            }
        }

        /// Write the file, creating the autostart folder if needed.
        pub(super) fn write(&self, contents: &str) -> Result<(), AutostartError> {
            if let Some(folder) = self.path.parent() {
                fs::create_dir_all(folder).map_err(|error| self.error(error))?;
            }
            fs::write(&self.path, contents).map_err(|error| self.error(error))
        }

        /// Delete the file; a missing one is not an error.
        pub(super) fn remove(&self) -> Result<(), AutostartError> {
            match fs::remove_file(&self.path) {
                Err(error) if !is_not_found(&error) => Err(self.error(error)),
                _ => Ok(()),
            }
        }
    }

    /// The `.desktop` file that starts `exe` hidden in the tray.
    pub(super) fn contents(exe: &Path) -> Result<String, AutostartError> {
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName=Tack\nComment=Sticky notes\n\
             Exec={} {HIDDEN_ARG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exec_quote(utf8(exe)?)
        ))
    }

    /// Quote `path` for an `Exec=` line, following the Desktop Entry specification.
    ///
    /// Inside the quotes `"`, `` ` ``, `$` and `\` are escaped with a backslash; then, since
    /// `Exec` is a string value, every backslash is escaped again. `%` starts a field code,
    /// so a literal one is doubled.
    fn exec_quote(path: &str) -> String {
        let mut quoted = String::with_capacity(path.len() + 2);
        quoted.push('"');
        for character in path.chars() {
            match character {
                // `\"` in the command, written as `\\"` in the file.
                '"' | '`' | '$' => {
                    quoted.push_str(r"\\");
                    quoted.push(character);
                }
                // `\\` in the command, written as `\\\\` in the file.
                '\\' => quoted.push_str(r"\\\\"),
                '%' => quoted.push_str("%%"),
                _ => quoted.push(character),
            }
        }
        quoted.push('"');
        quoted
    }

    /// An entry in a throwaway folder, so tests never touch the real autostart folder.
    #[cfg(test)]
    pub(super) fn test_entry(_name: &str) -> (Entry, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("autostart").join("tack.desktop");
        (Entry { path }, dir)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn exec_paths_are_quoted_and_escaped() {
            assert_eq!(exec_quote("/opt/my apps/tack"), r#""/opt/my apps/tack""#);
            assert_eq!(exec_quote(r#"/a"$`\%"#), r#""/a\\"\\$\\`\\\\%%""#);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_appimage_starts_from_its_file() {
        let executable = || Ok(PathBuf::from("/tmp/.mount_TackX/usr/bin/tack"));
        let appimage = Some(OsString::from("/home/a/Apps/Tack.AppImage"));
        let path = launcher_path(appimage, executable).expect("path");
        assert_eq!(path, Path::new("/home/a/Apps/Tack.AppImage"));
        for unset in [None, Some(OsString::new())] {
            let path = launcher_path(unset, executable).expect("path");
            assert_eq!(path, Path::new("/tmp/.mount_TackX/usr/bin/tack"));
        }
        let unknown = launcher_path(None, || Err(io::Error::other("gone")));
        assert!(matches!(unknown, Err(AutostartError::UnknownExe(_))));
    }

    fn exe(name: &str) -> PathBuf {
        std::env::temp_dir().join("Tack test").join(name)
    }

    #[test]
    fn enabling_writes_a_hidden_start_entry_and_disabling_removes_it() {
        let (entry, _guard) = platform::test_entry("toggle");
        let autostart = Autostart { entry };

        autostart.set_enabled(true, &exe("tack")).expect("enable");
        let command = autostart.entry.read().expect("read").expect("entry exists");
        assert!(command.contains("Tack test") && command.contains(HIDDEN_ARG));
        assert!(autostart.refresh(&exe("tack")).expect("refresh"));

        autostart.set_enabled(false, &exe("tack")).expect("disable");
        assert!(!autostart.refresh(&exe("tack")).expect("refresh"));
        // Turning off twice is fine.
        autostart
            .set_enabled(false, &exe("tack"))
            .expect("disable again");
    }

    #[test]
    fn refresh_follows_a_moved_app_but_never_enables() {
        let (entry, _guard) = platform::test_entry("refresh");
        let autostart = Autostart { entry };
        assert!(!autostart.refresh(&exe("old")).expect("refresh"));
        assert_eq!(autostart.entry.read().expect("read"), None);

        autostart.set_enabled(true, &exe("old")).expect("enable");
        assert!(autostart.refresh(&exe("new")).expect("refresh"));
        let command = autostart.entry.read().expect("read").expect("entry exists");
        assert!(command.contains("new") && !command.contains("old"));
    }
}
