use ghostty_vt_sys::{GhosttyColorRgb, ghostty_color_palette_default};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn rgba(self) -> u32 {
        (self.r as u32) << 24 | (self.g as u32) << 16 | (self.b as u32) << 8 | 0xFF
    }

    pub(super) const fn from_raw(raw: GhosttyColorRgb) -> Self {
        Self {
            r: raw.r,
            g: raw.g,
            b: raw.b,
        }
    }

    pub(super) const fn raw(self) -> GhosttyColorRgb {
        GhosttyColorRgb {
            r: self.r,
            g: self.g,
            b: self.b,
        }
    }

    // Rec. 601 luma times 1000; under half of white reads as a dark theme.
    pub(super) fn is_dark(self) -> bool {
        let luma = 299 * u32::from(self.r) + 587 * u32::from(self.g) + 114 * u32::from(self.b);
        luma < 128_000
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Option<Rgb>,
    pub palette: [Rgb; 16],
}

impl Default for Theme {
    fn default() -> Self {
        let palette = default_palette();
        let mut base = [Rgb::default(); 16];
        for (slot, raw) in base.iter_mut().zip(palette) {
            *slot = Rgb::from_raw(raw);
        }
        Self {
            foreground: base[15],
            background: base[0],
            cursor: None,
            palette: base,
        }
    }
}

pub(super) fn default_palette() -> [GhosttyColorRgb; 256] {
    let mut palette = [GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256];
    // SAFETY: the call writes exactly 256 entries into the array.
    unsafe { ghostty_color_palette_default(palette.as_mut_ptr()) };
    palette
}

pub(super) const fn blend_half(a: u32, b: u32) -> u32 {
    let mut out = 0xFF;
    let mut shift = 8;
    while shift < 32 {
        let x = (a >> shift) & 0xFF;
        let y = (b >> shift) & 0xFF;
        out |= ((x + y) / 2) << shift;
        shift += 8;
    }
    out
}
