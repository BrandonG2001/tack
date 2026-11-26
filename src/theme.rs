//! UI themes and font setup.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, Visuals, style::WidgetVisuals,
};
use serde::{Deserialize, Serialize};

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

/// Matching regular/bold system font files to try, in order of preference.
fn system_font_candidates() -> Vec<(PathBuf, PathBuf)> {
    if cfg!(windows) {
        let fonts = std::env::var_os("WINDIR")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("Fonts");
        return vec![(fonts.join("segoeui.ttf"), fonts.join("segoeuib.ttf"))];
    }
    // Common locations across Debian/Ubuntu, Fedora and Arch based distributions, paired with
    // the suffix of the regular face (DejaVu uses none, Noto and Liberation use "-Regular").
    let base = PathBuf::from("/usr/share/fonts");
    [
        ("truetype/dejavu/DejaVuSans", ""),
        ("TTF/DejaVuSans", ""),
        ("dejavu-sans-fonts/DejaVuSans", ""),
        ("truetype/noto/NotoSans", "-Regular"),
        ("noto/NotoSans", "-Regular"),
        ("truetype/liberation/LiberationSans", "-Regular"),
        ("liberation-sans/LiberationSans", "-Regular"),
    ]
    .iter()
    .map(|(stem, regular_suffix)| {
        (
            base.join(format!("{stem}{regular_suffix}.ttf")),
            base.join(format!("{stem}-Bold.ttf")),
        )
    })
    .collect()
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
    let (regular, bold) = system_font_candidates()
        .into_iter()
        .find_map(|(regular, bold)| {
            Some((std::fs::read(regular).ok()?, std::fs::read(bold).ok()?))
        })?;

    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "system-regular".to_owned(),
        Arc::new(FontData::from_owned(regular)),
    );
    fonts.font_data.insert(
        "system-bold".to_owned(),
        Arc::new(FontData::from_owned(bold)),
    );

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
    fn font_candidates_are_pairs_of_ttf_files() {
        let candidates = system_font_candidates();
        assert!(!candidates.is_empty());
        for (regular, bold) in candidates {
            assert_ne!(regular, bold);
            assert!(regular.extension().is_some_and(|ext| ext == "ttf"));
        }
    }

    #[test]
    fn apply_sets_theme_on_context() {
        let ctx = egui::Context::default();
        AppTheme::Light.apply(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Light);
    }
}
