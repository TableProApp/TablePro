use std::ops::{BitOr, BitOrAssign};

use ghostty_vt_sys::{
    GHOSTTY_KEY_ACTION_PRESS, GHOSTTY_KEY_ACTION_RELEASE, GHOSTTY_KEY_ACTION_REPEAT,
    GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT, GHOSTTY_KEY_ENCODER_OPT_WIN32_INPUT, GHOSTTY_OPTION_AS_ALT_FALSE,
    GHOSTTY_OPTION_AS_ALT_LEFT, GHOSTTY_OPTION_AS_ALT_RIGHT, GHOSTTY_OPTION_AS_ALT_TRUE, GHOSTTY_SUCCESS,
    GhosttyKeyAction, GhosttyKeyEventWin32, GhosttyOptionAsAlt, GhosttyString, ghostty_key_encoder_encode,
    ghostty_key_encoder_set, ghostty_key_encoder_set_from_terminal, ghostty_key_event_set_action,
    ghostty_key_event_set_composing, ghostty_key_event_set_consumed_mods, ghostty_key_event_set_key,
    ghostty_key_event_set_mods, ghostty_key_event_set_unshifted_codepoint, ghostty_key_event_set_utf8,
    ghostty_key_event_set_win32,
};

use super::mouse::encode_with;
use super::{Key, Terminal};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods(u16);

impl Mods {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CTRL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const CAPS_LOCK: Self = Self(1 << 4);
    pub const NUM_LOCK: Self = Self(1 << 5);
    // A side bit means the right-hand key, and only counts with its modifier set.
    pub const SHIFT_RIGHT: Self = Self(1 << 6);
    pub const CTRL_RIGHT: Self = Self(1 << 7);
    pub const ALT_RIGHT: Self = Self(1 << 8);
    pub const SUPER_RIGHT: Self = Self(1 << 9);

    const KNOWN: u16 = (1 << 10) - 1;

    pub const fn from_bits(bits: u16) -> Self {
        Self(bits & Self::KNOWN)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Mods {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Mods {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyAction {
    #[default]
    Press,
    Repeat,
    Release,
}

impl KeyAction {
    const fn raw(self) -> GhosttyKeyAction {
        match self {
            Self::Press => GHOSTTY_KEY_ACTION_PRESS,
            Self::Repeat => GHOSTTY_KEY_ACTION_REPEAT,
            Self::Release => GHOSTTY_KEY_ACTION_RELEASE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Win32Key {
    pub virtual_key: u16,
    pub scan_code: u16,
    pub extended: bool,
    pub unicode_char: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
    // The modifiers the platform used up to produce `text`, such as Shift for "A".
    pub consumed_mods: Mods,
    pub action: KeyAction,
    // What the layout produced before any Ctrl or Meta translation.
    pub text: Option<String>,
    pub unshifted: Option<char>,
    pub composing: bool,
    pub win32: Option<Win32Key>,
}

impl KeyEvent {
    pub fn new(key: Key) -> Self {
        Self {
            key,
            mods: Mods::NONE,
            consumed_mods: Mods::NONE,
            action: KeyAction::Press,
            text: None,
            unshifted: None,
            composing: false,
            win32: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptionAsAlt {
    #[default]
    None,
    Left,
    Right,
    Both,
}

impl OptionAsAlt {
    const fn raw(self) -> GhosttyOptionAsAlt {
        match self {
            Self::None => GHOSTTY_OPTION_AS_ALT_FALSE,
            Self::Left => GHOSTTY_OPTION_AS_ALT_LEFT,
            Self::Right => GHOSTTY_OPTION_AS_ALT_RIGHT,
            Self::Both => GHOSTTY_OPTION_AS_ALT_TRUE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyOptions {
    // Only macOS builds of the library read it.
    pub option_as_alt: OptionAsAlt,
    // ConPTY keeps mode 9001 set for good, so only the app knows whether the program asked for raw input.
    pub win32_input: bool,
}

const NO_WIN32: GhosttyKeyEventWin32 = GhosttyKeyEventWin32 {
    virtual_key: 0,
    scan_code: 0,
    extended: false,
    has_unicode_char: false,
    unicode_char: 0,
};

// The encoder derives control sequences from the key and mods; control and macOS function-key text confuses it.
fn usable_text(text: &str) -> bool {
    !text.is_empty()
        && !text
            .chars()
            .any(|c| c.is_control() || ('\u{F700}'..='\u{F8FF}').contains(&c))
}

impl Terminal {
    pub fn encode_key(&mut self, event: &KeyEvent, options: KeyOptions) -> Vec<u8> {
        self.key_text.clear();
        if let Some(text) = event.text.as_deref().filter(|text| usable_text(text)) {
            self.key_text.extend_from_slice(text.as_bytes());
        }
        let win32 = event.win32.map_or(NO_WIN32, |win32| GhosttyKeyEventWin32 {
            virtual_key: win32.virtual_key,
            scan_code: win32.scan_code,
            extended: win32.extended,
            has_unicode_char: win32.unicode_char.is_some(),
            unicode_char: win32.unicode_char.unwrap_or(0),
        });
        let option_as_alt = options.option_as_alt.raw();
        let win32_input = options.win32_input;
        // SAFETY: the encoder, event and terminal are live; option values have their documented types; the text
        // buffer is owned here and is cleared from the event before this block ends.
        unsafe {
            ghostty_key_encoder_set_from_terminal(self.key_encoder, self.raw);
            // set_from_terminal resets these two, so they go in after it, every time.
            ghostty_key_encoder_set(
                self.key_encoder,
                GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT,
                (&raw const option_as_alt).cast(),
            );
            ghostty_key_encoder_set(
                self.key_encoder,
                GHOSTTY_KEY_ENCODER_OPT_WIN32_INPUT,
                (&raw const win32_input).cast(),
            );
            ghostty_key_event_set_action(self.key_event, event.action.raw());
            ghostty_key_event_set_key(self.key_event, event.key.raw());
            ghostty_key_event_set_mods(self.key_event, event.mods.bits());
            ghostty_key_event_set_consumed_mods(self.key_event, event.consumed_mods.bits());
            ghostty_key_event_set_composing(self.key_event, event.composing);
            ghostty_key_event_set_unshifted_codepoint(self.key_event, event.unshifted.map_or(0, u32::from));
            // A refused struct leaves the last event's values in place, so clear them rather than keep stale ones.
            if ghostty_key_event_set_win32(self.key_event, win32) != GHOSTTY_SUCCESS {
                tracing::debug!(
                    virtual_key = win32.virtual_key,
                    "win32 key data out of range, left to the encoder"
                );
                ghostty_key_event_set_win32(self.key_event, NO_WIN32);
            }
            ghostty_key_event_set_utf8(
                self.key_event,
                GhosttyString {
                    ptr: self.key_text.as_ptr(),
                    len: self.key_text.len(),
                },
            );
            let out = encode_with(|buf, len, written| {
                ghostty_key_encoder_encode(self.key_encoder, self.key_event, buf, len, written)
            });
            ghostty_key_event_set_utf8(
                self.key_event,
                GhosttyString {
                    ptr: std::ptr::null(),
                    len: 0,
                },
            );
            out
        }
    }
}
