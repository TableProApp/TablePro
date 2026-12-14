use gtk4::{gdk, pango};
use libadwaita as adw;
use tablepro_linux_platform::{AppSettings, EditorFont};
use tablepro_terminal::{Rgb, Theme};

// The GNOME palette's sixteen ANSI colors, the ones GNOME's own terminals start with.
const GNOME_ANSI: [u32; 16] = [
    0x241f31, 0xc01c28, 0x2ec27e, 0xf5c211, 0x1e78e4, 0x9841bb, 0x0ab9dc, 0xc0bfbc, 0x5e5c64, 0xed333b, 0x57e389,
    0xf8e45c, 0x51a1ff, 0xc061cb, 0x4fd2fd, 0xf6f5f4,
];

const LIGHT: (u32, u32) = (0x000000, 0xffffff);
const DARK: (u32, u32) = (0xffffff, 0x1e1e1e);

fn rgb(packed: u32) -> Rgb {
    let [_, r, g, b] = packed.to_be_bytes();
    Rgb::new(r, g, b)
}

fn parsed(color: Option<impl AsRef<str>>) -> Option<Rgb> {
    let color = gdk::RGBA::parse(color?.as_ref()).ok()?;
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Rgb::new(
        channel(color.red()),
        channel(color.green()),
        channel(color.blue()),
    ))
}

// Text and background from the editor's style scheme, so the terminal sits in the same colors as the SQL beside it.
pub(crate) fn theme(settings: &AppSettings) -> Theme {
    let dark = adw::StyleManager::default().is_dark();
    let (foreground, background) = if dark { DARK } else { LIGHT };
    let mut theme = Theme {
        foreground: rgb(foreground),
        background: rgb(background),
        cursor: None,
        palette: GNOME_ANSI.map(rgb),
    };
    let Some(scheme) = crate::ui::style_scheme_resolver::scheme(&settings.style_scheme()) else {
        return theme;
    };
    if let Some(text) = scheme.style("text") {
        if text.is_foreground_set()
            && let Some(color) = parsed(text.foreground())
        {
            theme.foreground = color;
        }
        if text.is_background_set()
            && let Some(color) = parsed(text.background())
        {
            theme.background = color;
        }
    }
    if let Some(cursor) = scheme.style("cursor")
        && cursor.is_foreground_set()
    {
        theme.cursor = parsed(cursor.foreground());
    }
    theme
}

pub(crate) fn font(settings: &AppSettings) -> pango::FontDescription {
    let description = match settings.editor_font() {
        EditorFont::Custom(description) => description,
        EditorFont::System => adw::StyleManager::default().monospace_font_name().to_string(),
    };
    let mut font = pango::FontDescription::from_string(&description);
    if font.family().is_none_or(|family| family.is_empty()) {
        font.set_family("Monospace");
    }
    if font.size() <= 0 {
        font.set_size(11 * pango::SCALE);
    }
    font
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_unpacks_to_its_channels() {
        assert_eq!(rgb(0x1e78e4), Rgb::new(0x1e, 0x78, 0xe4));
        assert_eq!(GNOME_ANSI.map(rgb)[15], Rgb::new(0xf6, 0xf5, 0xf4));
    }

    #[test]
    fn a_css_color_parses_to_rgb() {
        assert_eq!(parsed(Some("#336699")), Some(Rgb::new(0x33, 0x66, 0x99)));
        assert_eq!(parsed(Some("not a color")), None);
        assert_eq!(parsed(None::<&str>), None);
    }
}
