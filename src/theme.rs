//! UI themes and font setup.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, Visuals, style::WidgetVisuals,
};
use serde::{Deserialize, Serialize};
// `as _` imports a trait only for its methods (here `attributes`), without naming it.
use skrifa::{MetadataProvider as _, attribute::Weight};

use crate::markup::MarkupTheme;

/// Name of the font family holding real bold glyphs.
const BOLD_FAMILY: &str = "bold";

/// Base font size of note text in points.
const NOTE_FONT_SIZE: f32 = 15.0;

/// Color theme of the whole application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppTheme {
    /// Neutral dark theme (default).
    #[default]
    Dark,
    /// Light theme.
    Light,
    /// Dark theme with navy tones.
    DarkBlue,
    /// Mid-gray theme.
    Gray,
}

/// Fill colors that distinguish the custom dark-based themes.
struct Palette {
    panel: Color32,
    window: Color32,
    extreme: Color32,
    faint: Color32,
    widget: Color32,
    widget_hovered: Color32,
    selection: Color32,
}

impl Palette {
    /// Apply this palette on top of egui's dark visuals.
    fn into_visuals(self) -> Visuals {
        let mut visuals = Visuals::dark();
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.window;
        visuals.extreme_bg_color = self.extreme;
        visuals.faint_bg_color = self.faint;
        visuals.code_bg_color = self.faint;
        visuals.selection.bg_fill = self.selection;
        let paint = |widget: &mut WidgetVisuals, fill: Color32| {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
        };
        paint(&mut visuals.widgets.inactive, self.widget);
        paint(&mut visuals.widgets.hovered, self.widget_hovered);
        paint(&mut visuals.widgets.active, self.widget_hovered);
        visuals
    }
}

impl AppTheme {
    /// Every theme, in menu order.
    pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::DarkBlue, Self::Gray];

    /// Human readable name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::DarkBlue => "Dark blue",
            Self::Gray => "Gray",
        }
    }

    /// egui visuals implementing this theme.
    #[must_use]
    pub fn visuals(self) -> Visuals {
        match self {
            Self::Dark => Visuals::dark(),
            Self::Light => Visuals::light(),
            Self::DarkBlue => Palette {
                panel: Color32::from_rgb(0x1B, 0x23, 0x33),
                window: Color32::from_rgb(0x1E, 0x27, 0x38),
                extreme: Color32::from_rgb(0x12, 0x18, 0x26),
                faint: Color32::from_rgb(0x23, 0x2D, 0x40),
                widget: Color32::from_rgb(0x2A, 0x35, 0x50),
                widget_hovered: Color32::from_rgb(0x34, 0x42, 0x6A),
                selection: Color32::from_rgb(0x3A, 0x5A, 0x99),
            }
            .into_visuals(),
            Self::Gray => Palette {
                panel: Color32::from_gray(0x3A),
                window: Color32::from_gray(0x40),
                extreme: Color32::from_gray(0x2E),
                faint: Color32::from_gray(0x44),
                widget: Color32::from_gray(0x4A),
                widget_hovered: Color32::from_gray(0x56),
                selection: Color32::from_rgb(0x4A, 0x6A, 0x8A),
            }
            .into_visuals(),
        }
    }

    /// Make this theme active for every window of `ctx`.
    pub fn apply(self, ctx: &egui::Context) {
        let visuals = self.visuals();
        let theme = if visuals.dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_visuals_of(theme, visuals);
        ctx.set_theme(theme);
    }

    /// Markup colors and fonts matching this theme.
    ///
    /// # Arguments
    ///
    /// * `bold_family` - Font family with bold glyphs, if available
    #[must_use]
    pub fn markup_theme(self, bold_family: Option<FontFamily>) -> MarkupTheme {
        let visuals = self.visuals();
        MarkupTheme {
            font_size: NOTE_FONT_SIZE,
            text_color: visuals.text_color(),
            strong_color: visuals.strong_text_color(),
            marker_color: visuals.weak_text_color(),
            accent_color: visuals.hyperlink_color,
            code_background: visuals.code_bg_color,
            bold_family,
        }
    }
}

/// One face of a font file. A collection (`.ttc`) holds several faces, told apart by index.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FaceRef {
    /// The font file.
    path: PathBuf,
    /// Index of the face in the file; 0 for a file holding one face.
    index: u32,
}

impl FaceRef {
    /// The first (usually only) face of the font file at `path`.
    fn file(path: PathBuf) -> Self {
        Self { path, index: 0 }
    }
}

/// A regular face and the bold face to pair with it.
type FacePair = (FaceRef, FaceRef);

/// Read a face and its weight, or `None` if the file is missing or egui could not parse it
/// (egui panics on a font it cannot parse, so every face is checked here first).
fn load_face(face: &FaceRef) -> Option<(FontData, Weight)> {
    let bytes = std::fs::read(&face.path).ok()?;
    // `skrifa` is the font parser egui itself uses. Only the header tables are read here.
    let weight = skrifa::FontRef::from_index(&bytes, face.index)
        .ok()?
        .attributes()
        .weight;
    // `..` fills the remaining fields from the value after it, like `dict(base, index=...)`.
    let data = FontData {
        index: face.index,
        ..FontData::from_owned(bytes)
    };
    Some((data, weight))
}

/// Load a regular/bold pair, or `None` unless both load and only the second is bold.
fn load_pair((regular, bold): &FacePair) -> Option<(FontData, FontData)> {
    if regular == bold {
        return None;
    }
    let (regular, regular_weight) = load_face(regular)?;
    let (bold, bold_weight) = load_face(bold)?;
    // Semibold (600) and heavier count as bold.
    (regular_weight < Weight::SEMI_BOLD && bold_weight >= Weight::SEMI_BOLD)
        .then_some((regular, bold))
}

/// Regular/bold system font pairs to try, in order of preference.
#[cfg(windows)]
fn font_pairs() -> impl Iterator<Item = FacePair> {
    let fonts = std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts");
    std::iter::once((
        FaceRef::file(fonts.join("segoeui.ttf")),
        FaceRef::file(fonts.join("segoeuib.ttf")),
    ))
}

/// Regular/bold system font pairs to try, in order of preference: the desktop's sans-serif
/// font as fontconfig picks it, then well-known fonts in the font folders.
#[cfg(not(windows))]
fn font_pairs() -> impl Iterator<Item = FacePair> {
    // `once_with` runs its closure only when the iterator gets that far, so the folders are
    // searched only if fontconfig found nothing usable.
    fontconfig_pair().into_iter().chain(
        std::iter::once_with(|| linux_fonts::search_font_dirs(&linux_fonts::font_dirs())).flatten(),
    )
}

/// The faces fontconfig picks for regular and bold sans-serif text, if `fc-match` runs.
#[cfg(not(windows))]
fn fontconfig_pair() -> Option<FacePair> {
    use std::process::{Command, Stdio};

    let query = |weight: &str| {
        Command::new("fc-match")
            .args([
                "-f",
                "%{file}\n%{index}",
                &format!("sans-serif:weight={weight}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    };
    // Both run at once: most of the time goes into each loading the fontconfig cache.
    let regular = query("regular");
    let bold = query("bold");
    // Wait for both before returning, so no process is left behind.
    let face = |child: Option<std::process::Child>| {
        let output = child?.wait_with_output().ok()?;
        output
            .status
            .success()
            .then(|| linux_fonts::parse_fc_match(&output.stdout))?
    };
    let (regular, bold) = (face(regular), face(bold));
    Some((regular?, bold?))
}

/// Finding font files on Linux without fontconfig's help.
#[cfg(not(windows))]
mod linux_fonts {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use super::{FacePair, FaceRef};

    /// File names of well-known regular/bold pairs, in order of preference.
    const KNOWN_PAIRS: [[&str; 2]; 3] = [
        ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf"],
        ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf"],
        ["LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf"],
    ];

    /// How many folders deep to look below a font folder (`truetype/dejavu/` is 2).
    const MAX_DEPTH: usize = 4;

    /// Parse `fc-match -f '%{file}\n%{index}'` output into a face.
    pub(super) fn parse_fc_match(output: &[u8]) -> Option<FaceRef> {
        let (file, index) = std::str::from_utf8(output).ok()?.rsplit_once('\n')?;
        let path = PathBuf::from(file);
        path.is_absolute().then_some(FaceRef {
            path,
            index: index.trim().parse().ok()?,
        })
    }

    /// Font folders, as fontconfig searches them by default: the user's, then the system's.
    pub(super) fn font_dirs() -> Vec<PathBuf> {
        // `dirs::font_dir` is `$XDG_DATA_HOME/fonts`, by default `~/.local/share/fonts`.
        font_dirs_from(
            dirs::font_dir(),
            dirs::home_dir(),
            std::env::var_os("XDG_DATA_DIRS"),
        )
    }

    /// [`font_dirs`] for the given user font folder, home folder and `XDG_DATA_DIRS` value.
    fn font_dirs_from(
        user_fonts: Option<PathBuf>,
        home: Option<PathBuf>,
        data_dirs: Option<OsString>,
    ) -> Vec<PathBuf> {
        // An unset or empty `XDG_DATA_DIRS` means the default, as the XDG spec says.
        let data_dirs = data_dirs
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        user_fonts
            .into_iter()
            .chain(home.map(|home| home.join(".fonts")))
            .chain(std::env::split_paths(&data_dirs).map(|dir| dir.join("fonts")))
            .collect()
    }

    /// Find the well-known regular/bold pairs under `roots`.
    ///
    /// # Returns
    ///
    /// The pairs with both files present, in order of preference. A file found under an
    /// earlier root wins over one with the same name under a later one.
    pub(super) fn search_font_dirs(roots: &[PathBuf]) -> Vec<FacePair> {
        let mut found: [[Option<PathBuf>; 2]; KNOWN_PAIRS.len()] = Default::default();
        for root in roots {
            visit(root, 0, &mut found);
        }
        found
            .into_iter()
            .filter_map(|[regular, bold]| Some((FaceRef::file(regular?), FaceRef::file(bold?))))
            .collect()
    }

    /// Record the known font files in `dir` and the folders below it in `found`.
    fn visit(dir: &Path, depth: usize, found: &mut [[Option<PathBuf>; 2]; KNOWN_PAIRS.len()]) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        // `flatten` skips entries that could not be read, as `Option`/`Result` iterate as 0 or 1
        // items.
        for entry in entries.flatten() {
            // `file_type` does not follow links, so a linked folder is never entered (no loops),
            // while a linked font file is still matched by name.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < MAX_DEPTH {
                    visit(&entry.path(), depth + 1, found);
                }
                continue;
            }
            let name = entry.file_name();
            let slots = KNOWN_PAIRS.iter().flatten().zip(found.iter_mut().flatten());
            for (known, slot) in slots {
                if slot.is_none() && name == *known {
                    *slot = Some(entry.path());
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_fc_match_output() {
            let face = parse_fc_match(b"/usr/share/fonts/Noto Sans CJK.ttc\n2").expect("face");
            assert_eq!(face.path, Path::new("/usr/share/fonts/Noto Sans CJK.ttc"));
            assert_eq!(face.index, 2);
            for bad in [
                &b""[..],
                b"/a.ttf",
                b"relative.ttf\n0",
                b"/a.ttf\nx",
                b"\xFF\n0",
            ] {
                assert_eq!(parse_fc_match(bad), None, "{bad:?}");
            }
        }

        #[test]
        fn finds_complete_pairs_in_preference_order() {
            let user = tempfile::tempdir().expect("temp dir");
            let system = tempfile::tempdir().expect("temp dir");
            let touch = |dir: &Path, name: &str| {
                std::fs::create_dir_all(dir).expect("dir");
                std::fs::write(dir.join(name), b"").expect("write");
            };
            let liberation = system.path().join("truetype/liberation");
            touch(&liberation, "LiberationSans-Regular.ttf");
            touch(&liberation, "LiberationSans-Bold.ttf");
            let dejavu = user.path().join("a/b/dejavu");
            touch(&dejavu, "DejaVuSans.ttf");
            touch(&dejavu, "DejaVuSans-Bold.ttf");
            // Only half of the Noto pair, and the DejaVu pair again in a later root.
            touch(system.path(), "NotoSans-Regular.ttf");
            touch(system.path(), "DejaVuSans.ttf");
            let missing = PathBuf::from("/no/such/folder");

            let roots = [
                missing,
                user.path().to_path_buf(),
                system.path().to_path_buf(),
            ];
            let pairs = search_font_dirs(&roots);

            let pair = |dir: &Path, [regular, bold]: [&str; 2]| {
                (
                    FaceRef::file(dir.join(regular)),
                    FaceRef::file(dir.join(bold)),
                )
            };
            assert_eq!(
                pairs,
                [
                    pair(&dejavu, KNOWN_PAIRS[0]),
                    pair(&liberation, KNOWN_PAIRS[2])
                ]
            );
        }

        #[test]
        fn font_dirs_put_the_user_folders_first() {
            let user = Some(PathBuf::from("/home/a/.local/share/fonts"));
            let home = Some(PathBuf::from("/home/a"));
            let expected = [
                "/home/a/.local/share/fonts",
                "/home/a/.fonts",
                "/usr/local/share/fonts",
                "/usr/share/fonts",
            ];
            for data_dirs in [None, Some(OsString::new())] {
                let dirs = font_dirs_from(user.clone(), home.clone(), data_dirs);
                assert_eq!(dirs, expected.map(PathBuf::from));
            }
            let dirs = font_dirs_from(None, None, Some("/opt/share".into()));
            assert_eq!(dirs, [PathBuf::from("/opt/share/fonts")]);
        }
    }
}

/// Install fonts on `ctx`, preferring a native regular/bold system font pair.
///
/// egui's bundled font has no bold face, so real bold text needs a system font. Bundled fonts
/// stay registered as fallbacks for symbols and emoji.
///
/// # Returns
///
/// The font family to use for bold text, or `None` if no bold font was found (bold text is
/// then emphasized by color only).
pub fn install_fonts(ctx: &egui::Context) -> Option<FontFamily> {
    let (regular, bold) = font_pairs().find_map(|pair| load_pair(&pair))?;

    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("system-regular".to_owned(), Arc::new(regular));
    fonts
        .font_data
        .insert("system-bold".to_owned(), Arc::new(bold));

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "system-regular".to_owned());
    let mut bold_chain = proportional.clone();
    bold_chain[0] = "system-bold".to_owned();

    let bold_family = FontFamily::Name(BOLD_FAMILY.into());
    fonts.families.insert(bold_family.clone(), bold_chain);
    ctx.set_fonts(fonts);
    Some(bold_family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_light_theme_is_light() {
        for theme in AppTheme::ALL {
            assert_eq!(
                theme.visuals().dark_mode,
                theme != AppTheme::Light,
                "{theme:?}"
            );
        }
    }

    #[test]
    fn custom_themes_differ_from_dark() {
        let dark = Visuals::dark().panel_fill;
        assert_ne!(AppTheme::DarkBlue.visuals().panel_fill, dark);
        assert_ne!(AppTheme::Gray.visuals().panel_fill, dark);
    }

    #[test]
    fn markup_theme_keeps_bold_family() {
        let family = FontFamily::Name("x".into());
        let markup = AppTheme::Dark.markup_theme(Some(family.clone()));
        assert_eq!(markup.bold_family, Some(family));
    }

    #[test]
    fn missing_or_unparsable_fonts_do_not_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let junk = dir.path().join("junk.ttf");
        std::fs::write(&junk, b"not a font").expect("write");
        let missing = FaceRef::file(dir.path().join("missing.ttf"));
        assert!(load_face(&missing).is_none());
        assert!(load_pair(&(FaceRef::file(junk), missing)).is_none());
    }

    #[test]
    fn pairs_load_only_as_distinct_regular_then_bold_faces() {
        let found = font_pairs().find(|pair| load_pair(pair).is_some());
        // Windows always has Segoe UI; a Linux machine may have no bold font at all.
        assert!(
            found.is_some() || cfg!(not(windows)),
            "Segoe UI should load"
        );
        let Some((regular, bold)) = found else {
            return;
        };
        assert!(load_pair(&(bold.clone(), regular.clone())).is_none());
        assert!(load_pair(&(regular.clone(), regular)).is_none());
    }

    #[test]
    fn apply_sets_theme_on_context() {
        let ctx = egui::Context::default();
        AppTheme::Light.apply(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Light);
    }
}
