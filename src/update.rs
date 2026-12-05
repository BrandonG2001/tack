//! Optional check for a newer release of Tack on GitHub.
//!
//! When the user turns it on, a background thread asks GitHub for the latest release once at
//! start and then once a day. The request carries nothing about the user or their notes: it is
//! a plain HTTPS `GET` of a public page, with `Tack/<version>` as the user agent. Nothing is
//! downloaded or installed; the list window only shows a link to the release.

use std::fmt;
use std::io::ErrorKind;
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

/// GitHub API address of the newest published release (drafts and pre-releases are skipped).
pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/BrandonG2001/tack/releases/latest";

/// Every release page starts with this; a link elsewhere is refused.
const RELEASE_PAGE_PREFIX: &str = "https://github.com/BrandonG2001/tack/releases/";

/// Time between two checks while Tack keeps running.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Longest a check may take, connecting and reading included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a check found no answer.
#[derive(Debug, Error)]
pub enum UpdateError {
    /// No connection, a timeout, or an HTTP error status.
    #[error("could not reach GitHub: {0}")]
    Request(String),
    /// The answer was not the expected JSON.
    #[error("unexpected answer from GitHub: {0}")]
    Answer(#[from] serde_json::Error),
    /// The release tag is not a version number.
    #[error("release tag {0:?} is not a version")]
    Version(String),
    /// The release link does not point to Tack's release pages.
    #[error("release link {0:?} is not a Tack release page")]
    Link(String),
}

/// A version number `MAJOR.MINOR.PATCH`, with or without a pre-release suffix such as `-rc.1`.
///
/// Ordered as Semantic Versioning orders them, except that two pre-releases of the same
/// numbers count as equal (GitHub's latest release is never a pre-release, so it does not
/// matter which pre-release is newer).
///
/// # Examples
///
/// ```
/// use tack::update::Version;
///
/// let release: Version = "v1.0.0".parse().expect("version");
/// let candidate: Version = "1.0.0-rc.1".parse().expect("version");
/// assert!(candidate < release);
/// ```
// Deriving `Ord` compares the fields in order, so `released` decides only between equal
// numbers, with `false` (a pre-release) before `true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    /// `false` for a pre-release.
    released: bool,
}

impl Version {
    /// The version of this build of Tack.
    #[must_use]
    pub fn current() -> Self {
        env!("CARGO_PKG_VERSION")
            .parse()
            .expect("the package version in Cargo.toml is MAJOR.MINOR.PATCH")
    }
}

impl FromStr for Version {
    type Err = UpdateError;

    /// Read `1.2.3`, `v1.2.3` or `1.2.3-rc.1`.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::Version`] for anything else.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || UpdateError::Version(text.to_owned());
        let bare = text.strip_prefix('v').unwrap_or(text);
        // `split_once` gives `Some((before, after))` at the first `-`, like Python's
        // `partition`; build metadata (`+...`) is not used by Tack's tags.
        let (numbers, released) = match bare.split_once('-') {
            Some((numbers, _)) => (numbers, false),
            None => (bare, true),
        };
        let mut parts = numbers.split('.').map(|part| part.parse::<u64>().ok());
        // `Some(Some(n))`: a part that is a number. `parts.next()` is `None` past the end.
        let (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        Ok(Self {
            major,
            minor,
            patch,
            released,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.released {
            formatter.write_str(" (pre-release)")?;
        }
        Ok(())
    }
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its version.
    pub version: Version,
    /// Its page on GitHub, with the release notes and the downloads.
    pub url: String,
}

/// Read GitHub's answer about the latest release.
///
/// # Arguments
///
/// * `json` - Body of a `GET` of [`LATEST_RELEASE_API`]
///
/// # Errors
///
/// Returns [`UpdateError::Answer`] if the fields are missing, [`UpdateError::Version`] if the
/// tag is not a version, and [`UpdateError::Link`] if the page is not one of Tack's releases.
pub fn parse_latest(json: &str) -> Result<Release, UpdateError> {
    /// The two fields used, of the many in GitHub's answer (the others are skipped).
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
        html_url: String,
    }
    let latest: Latest = serde_json::from_str(json)?;
    // The link is opened in the browser, so it must stay on Tack's own pages.
    if !latest.html_url.starts_with(RELEASE_PAGE_PREFIX) {
        return Err(UpdateError::Link(latest.html_url));
    }
    Ok(Release {
        version: latest.tag_name.parse()?,
        url: latest.html_url,
    })
}

/// Where the latest release is looked up: GitHub, or a stand-in in tests.
///
/// `Send` lets it move to the checking thread.
pub trait ReleaseSource: Send {
    /// Fetch the JSON describing the latest release.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::Request`] if there is no answer.
    fn latest_json(&mut self) -> Result<String, UpdateError>;
}

/// Asks GitHub's API through the system's `curl` (or `wget`, on Linux without `curl`).
///
/// Using the system's tool keeps an HTTPS library, and almost 2 MB, out of Tack, and follows
/// the system's certificates and proxy settings. Windows 10 and 11 include `curl.exe`.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitHub;

/// The command lines to try in turn, each a program and its arguments.
fn download_commands() -> Vec<Command> {
    let user_agent = concat!("Tack/", env!("CARGO_PKG_VERSION"));
    let accept = "Accept: application/vnd.github+json";
    let timeout = REQUEST_TIMEOUT.as_secs().to_string();
    let mut curl = Command::new(curl_program());
    curl.args(["--silent", "--show-error", "--fail", "--location"])
        .args(["--max-time", &timeout, "--user-agent", user_agent])
        .args(["--header", accept, LATEST_RELEASE_API]);
    let mut wget = Command::new("wget");
    wget.args(["--quiet", "--output-document=-", "--tries=1"])
        .arg(format!("--timeout={timeout}"))
        .arg(format!("--user-agent={user_agent}"))
        .arg(format!("--header={accept}"))
        .arg(LATEST_RELEASE_API);
    let mut commands = vec![curl, wget];
    for command in &mut commands {
        command.stdin(Stdio::null());
        hide_console(command);
    }
    commands
}

/// Windows' own `curl.exe`, named by its full path so that no other `curl` on the `PATH` (or
/// in the current folder) runs instead.
#[cfg(windows)]
fn curl_program() -> std::path::PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    std::path::Path::new(&windows)
        .join("System32")
        .join("curl.exe")
}

/// `curl`, found on the `PATH`.
#[cfg(not(windows))]
fn curl_program() -> &'static str {
    "curl"
}

/// Keep a console window from flashing up while the command runs (Tack has none of its own).
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    // `CommandExt` adds Windows-only methods to `Command`; importing the trait enables them.
    use std::os::windows::process::CommandExt;
    /// The `CREATE_NO_WINDOW` process creation flag.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Nothing to hide outside Windows.
#[cfg(not(windows))]
const fn hide_console(_command: &mut Command) {}

impl ReleaseSource for GitHub {
    fn latest_json(&mut self) -> Result<String, UpdateError> {
        for mut command in download_commands() {
            let program = command.get_program().to_string_lossy().into_owned();
            let output = match command.output() {
                Ok(output) => output,
                // Not installed: try the next one.
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(UpdateError::Request(format!("{program}: {error}"))),
            };
            if !output.status.success() {
                let message = String::from_utf8_lossy(&output.stderr);
                let message = message.trim();
                let reason = if message.is_empty() {
                    output.status.to_string()
                } else {
                    message.to_owned()
                };
                return Err(UpdateError::Request(format!("{program}: {reason}")));
            }
            return String::from_utf8(output.stdout)
                .map_err(|_| UpdateError::Request(String::from("the answer is not UTF-8")));
        }
        Err(UpdateError::Request(String::from(
            "neither curl nor wget is installed",
        )))
    }
}

/// The outcome of one check: the release if it is newer than this build, `None` if not.
pub type CheckResult = Result<Option<Release>, UpdateError>;

/// Look up the latest release once.
///
/// # Arguments
///
/// * `source` - Where to ask
/// * `current` - The running version
///
/// # Returns
///
/// The latest release if it is newer than `current`, otherwise `None`.
///
/// # Errors
///
/// Returns the [`UpdateError`] of the request or of reading the answer.
pub fn check(source: &mut dyn ReleaseSource, current: Version) -> CheckResult {
    let release = parse_latest(&source.latest_json()?)?;
    Ok((release.version > current).then_some(release))
}

/// Where the checking thread leaves its newest result.
type ResultSlot = Arc<Mutex<Option<CheckResult>>>;

/// A background thread that checks for updates until it is dropped.
#[derive(Debug)]
pub struct UpdateChecker {
    /// Dropping this wakes the thread, which then ends, even mid-wait.
    _stop: Sender<()>,
    /// The newest result not yet picked up.
    result: ResultSlot,
}

impl UpdateChecker {
    /// Start checking: now, then every `interval`.
    ///
    /// # Arguments
    ///
    /// * `source` - Where to ask
    /// * `current` - The running version
    /// * `interval` - Time between checks
    /// * `on_result` - Called on the checking thread after each check, e.g. to wake the
    ///   window that shows the result; collect the result with [`Self::latest_result`]
    ///
    /// # Errors
    ///
    /// Returns an error if the thread cannot be started.
    pub fn spawn(
        mut source: Box<dyn ReleaseSource>,
        current: Version,
        interval: Duration,
        on_result: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (stop, stopped) = mpsc::channel::<()>();
        let result = ResultSlot::default();
        let report = Arc::clone(&result);
        thread::Builder::new()
            .name(String::from("tack-update-check"))
            .spawn(move || {
                loop {
                    let checked = check(source.as_mut(), current);
                    *lock(&report) = Some(checked);
                    on_result();
                    // Nothing is ever sent on `stop`: this waits `interval`, or ends early
                    // with `Disconnected` once the checker is dropped.
                    if stopped.recv_timeout(interval) != Err(RecvTimeoutError::Timeout) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            _stop: stop,
            result,
        })
    }

    /// The result of the newest check not yet picked up, if any. Never waits for a check.
    #[must_use]
    pub fn latest_result(&self) -> Option<CheckResult> {
        lock(&self.result).take()
    }
}

/// Lock the result slot. A panic while holding it cannot leave it half-written (it holds one
/// value), so a poisoned lock is used as it is.
fn lock(slot: &Mutex<Option<CheckResult>>) -> MutexGuard<'_, Option<CheckResult>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::Receiver;

    use super::*;

    /// Answers with the given bodies in turn, then with errors.
    struct Fake(Vec<Result<String, UpdateError>>);

    impl ReleaseSource for Fake {
        fn latest_json(&mut self) -> Result<String, UpdateError> {
            if self.0.is_empty() {
                return Err(UpdateError::Request("no more answers".to_owned()));
            }
            self.0.remove(0)
        }
    }

    fn answer(tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"{RELEASE_PAGE_PREFIX}tag/{tag}","draft":false}}"#
        )
    }

    fn version(text: &str) -> Version {
        text.parse().expect("version")
    }

    #[test]
    fn versions_are_read_and_ordered() {
        assert_eq!(version("v1.2.3"), version("1.2.3"));
        assert!(version("0.3.0") < version("0.3.1"));
        assert!(version("0.9.9") < version("0.10.0"));
        assert!(version("1.0.0-rc.1") < version("1.0.0"));
        assert!(version("0.9.0") < version("1.0.0-rc.1"));
        assert_eq!(version("1.0.0-rc.2").to_string(), "1.0.0 (pre-release)");
        for bad in ["", "v", "1.2", "1.2.3.4", "1.x.3", "1.2.3 ", "latest"] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?}");
        }
        // Tack's own version reads, release candidates (`1.0.0-rc.1`) included.
        let package = env!("CARGO_PKG_VERSION");
        let current = Version::current();
        assert!(package.starts_with(&format!(
            "{}.{}.{}",
            current.major, current.minor, current.patch
        )));
        assert_eq!(current.released, !package.contains('-'));
    }

    #[test]
    fn only_a_newer_release_is_reported() {
        let mut source = Fake(vec![Ok(answer("v1.0.0")), Ok(answer("v1.0.0"))]);
        let found = check(&mut source, version("0.3.0")).expect("check");
        let release = found.expect("newer");
        assert_eq!(release.version, version("1.0.0"));
        assert_eq!(release.url, format!("{RELEASE_PAGE_PREFIX}tag/v1.0.0"));
        assert_eq!(check(&mut source, version("1.0.0")).expect("check"), None);
    }

    /// Run by hand with `cargo test -- --ignored`: CI must not depend on GitHub's API limits.
    #[test]
    #[ignore = "asks the real GitHub API"]
    fn github_names_the_latest_release() {
        let release = parse_latest(&GitHub.latest_json().expect("answer")).expect("release");
        assert!(release.version >= version("0.3.0"));
    }

    #[test]
    fn bad_answers_are_errors() {
        let other_site = r#"{"tag_name":"v9.0.0","html_url":"https://example.com/tack"}"#;
        let mut source = Fake(vec![
            Ok("<html>rate limited</html>".to_owned()),
            Ok(r#"{"tag_name":"v9.0.0"}"#.to_owned()),
            Ok(other_site.to_owned()),
            Ok(answer("nightly")),
        ]);
        let current = version("0.3.0");
        assert!(matches!(
            check(&mut source, current),
            Err(UpdateError::Answer(_))
        ));
        assert!(matches!(
            check(&mut source, current),
            Err(UpdateError::Answer(_))
        ));
        assert!(matches!(
            check(&mut source, current),
            Err(UpdateError::Link(_))
        ));
        assert!(matches!(
            check(&mut source, current),
            Err(UpdateError::Version(_))
        ));
        assert!(matches!(
            check(&mut source, current),
            Err(UpdateError::Request(_))
        ));
    }

    /// The test's side of a checker that pauses after each check until the test lets it go.
    struct Paused {
        checker: UpdateChecker,
        checked: Receiver<()>,
        go_on: Sender<()>,
    }

    impl Paused {
        fn spawn(source: Fake, interval: Duration) -> Self {
            let (report, checked) = mpsc::channel();
            let (go_on, wait) = mpsc::channel::<()>();
            let checker =
                UpdateChecker::spawn(Box::new(source), version("1.0.0"), interval, move || {
                    // Errors only mean the test has finished with the checker.
                    report.send(()).ok();
                    wait.recv().ok();
                })
                .expect("spawn");
            Self {
                checker,
                checked,
                go_on,
            }
        }

        /// Wait for the next check, take its result and let the thread go on.
        fn next_result(&self) -> CheckResult {
            self.checked.recv_timeout(WAIT).expect("a check");
            let result = self.checker.latest_result().expect("a result");
            self.go_on.send(()).expect("thread waiting");
            result
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn the_checker_checks_again_after_the_interval() {
        let source = Fake(vec![Ok(answer("v0.1.0")), Ok(answer("v9.0.0"))]);
        let paused = Paused::spawn(source, Duration::ZERO);
        assert!(matches!(paused.next_result(), Ok(None)));
        let second = paused.next_result();
        assert!(matches!(second, Ok(Some(release)) if release.version == version("9.0.0")));
    }

    #[test]
    fn dropping_the_checker_ends_its_thread_without_waiting_for_the_interval() {
        let paused = Paused::spawn(Fake(Vec::new()), Duration::from_secs(3600));
        assert!(matches!(paused.next_result(), Err(UpdateError::Request(_))));
        drop(paused.checker);
        // The thread owned the sending side; it is gone once the thread has ended.
        assert_eq!(
            paused.checked.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}
