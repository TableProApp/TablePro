use gtk4::gdk;
use tablepro_terminal::{Key, Mods};

// XKB keycodes (evdev + 8), the codes GDK reports on X11 and Wayland, from libghostty-vt 1.1.0's keycodes.zig.
const XKB_KEYS: &[(u16, Key)] = &[
    (0x0009, Key::Escape),
    (0x000a, Key::Digit1),
    (0x000b, Key::Digit2),
    (0x000c, Key::Digit3),
    (0x000d, Key::Digit4),
    (0x000e, Key::Digit5),
    (0x000f, Key::Digit6),
    (0x0010, Key::Digit7),
    (0x0011, Key::Digit8),
    (0x0012, Key::Digit9),
    (0x0013, Key::Digit0),
    (0x0014, Key::Minus),
    (0x0015, Key::Equal),
    (0x0016, Key::Backspace),
    (0x0017, Key::Tab),
    (0x0018, Key::Q),
    (0x0019, Key::W),
    (0x001a, Key::E),
    (0x001b, Key::R),
    (0x001c, Key::T),
    (0x001d, Key::Y),
    (0x001e, Key::U),
    (0x001f, Key::I),
    (0x0020, Key::O),
    (0x0021, Key::P),
    (0x0022, Key::BracketLeft),
    (0x0023, Key::BracketRight),
    (0x0024, Key::Enter),
    (0x0025, Key::ControlLeft),
    (0x0026, Key::A),
    (0x0027, Key::S),
    (0x0028, Key::D),
    (0x0029, Key::F),
    (0x002a, Key::G),
    (0x002b, Key::H),
    (0x002c, Key::J),
    (0x002d, Key::K),
    (0x002e, Key::L),
    (0x002f, Key::Semicolon),
    (0x0030, Key::Quote),
    (0x0031, Key::Backquote),
    (0x0032, Key::ShiftLeft),
    (0x0033, Key::Backslash),
    (0x0034, Key::Z),
    (0x0035, Key::X),
    (0x0036, Key::C),
    (0x0037, Key::V),
    (0x0038, Key::B),
    (0x0039, Key::N),
    (0x003a, Key::M),
    (0x003b, Key::Comma),
    (0x003c, Key::Period),
    (0x003d, Key::Slash),
    (0x003e, Key::ShiftRight),
    (0x003f, Key::NumpadMultiply),
    (0x0040, Key::AltLeft),
    (0x0041, Key::Space),
    (0x0042, Key::CapsLock),
    (0x0043, Key::F1),
    (0x0044, Key::F2),
    (0x0045, Key::F3),
    (0x0046, Key::F4),
    (0x0047, Key::F5),
    (0x0048, Key::F6),
    (0x0049, Key::F7),
    (0x004a, Key::F8),
    (0x004b, Key::F9),
    (0x004c, Key::F10),
    (0x004d, Key::NumLock),
    (0x004e, Key::ScrollLock),
    (0x004f, Key::Numpad7),
    (0x0050, Key::Numpad8),
    (0x0051, Key::Numpad9),
    (0x0052, Key::NumpadSubtract),
    (0x0053, Key::Numpad4),
    (0x0054, Key::Numpad5),
    (0x0055, Key::Numpad6),
    (0x0056, Key::NumpadAdd),
    (0x0057, Key::Numpad1),
    (0x0058, Key::Numpad2),
    (0x0059, Key::Numpad3),
    (0x005a, Key::Numpad0),
    (0x005b, Key::NumpadDecimal),
    (0x005e, Key::IntlBackslash),
    (0x005f, Key::F11),
    (0x0060, Key::F12),
    (0x0061, Key::IntlRo),
    (0x0064, Key::Convert),
    (0x0065, Key::KanaMode),
    (0x0066, Key::NonConvert),
    (0x0068, Key::NumpadEnter),
    (0x0069, Key::ControlRight),
    (0x006a, Key::NumpadDivide),
    (0x006b, Key::PrintScreen),
    (0x006c, Key::AltRight),
    (0x006e, Key::Home),
    (0x006f, Key::ArrowUp),
    (0x0070, Key::PageUp),
    (0x0071, Key::ArrowLeft),
    (0x0072, Key::ArrowRight),
    (0x0073, Key::End),
    (0x0074, Key::ArrowDown),
    (0x0075, Key::PageDown),
    (0x0076, Key::Insert),
    (0x0077, Key::Delete),
    (0x0079, Key::AudioVolumeMute),
    (0x007a, Key::AudioVolumeDown),
    (0x007b, Key::AudioVolumeUp),
    (0x007c, Key::Power),
    (0x007d, Key::NumpadEqual),
    (0x007f, Key::Pause),
    (0x0081, Key::NumpadComma),
    (0x0084, Key::IntlYen),
    (0x0085, Key::MetaLeft),
    (0x0086, Key::MetaRight),
    (0x0087, Key::ContextMenu),
    (0x0088, Key::BrowserStop),
    (0x008d, Key::Copy),
    (0x008f, Key::Paste),
    (0x0091, Key::Cut),
    (0x0092, Key::Help),
    (0x0094, Key::LaunchApp2),
    (0x0096, Key::Sleep),
    (0x0097, Key::WakeUp),
    (0x0098, Key::LaunchApp1),
    (0x00a3, Key::LaunchMail),
    (0x00a4, Key::BrowserFavorites),
    (0x00a6, Key::BrowserBack),
    (0x00a7, Key::BrowserForward),
    (0x00a9, Key::Eject),
    (0x00ab, Key::MediaTrackNext),
    (0x00ac, Key::MediaPlayPause),
    (0x00ad, Key::MediaTrackPrevious),
    (0x00ae, Key::MediaStop),
    (0x00b3, Key::MediaSelect),
    (0x00b4, Key::BrowserHome),
    (0x00b5, Key::BrowserRefresh),
    (0x00bb, Key::NumpadParenLeft),
    (0x00bc, Key::NumpadParenRight),
    (0x00bf, Key::F13),
    (0x00c0, Key::F14),
    (0x00c1, Key::F15),
    (0x00c2, Key::F16),
    (0x00c3, Key::F17),
    (0x00c4, Key::F18),
    (0x00c5, Key::F19),
    (0x00c6, Key::F20),
    (0x00c7, Key::F21),
    (0x00c8, Key::F22),
    (0x00c9, Key::F23),
    (0x00ca, Key::F24),
    (0x00e1, Key::BrowserSearch),
];

pub(crate) fn key_of(keycode: u32) -> Key {
    u16::try_from(keycode)
        .ok()
        .and_then(|code| XKB_KEYS.binary_search_by_key(&code, |(xkb, _)| *xkb).ok())
        .map_or(Key::Unidentified, |index| XKB_KEYS[index].1)
}

// GDK names no side, so the right-hand keys held down are tracked from their own presses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RightSide(u16);

impl RightSide {
    pub(crate) fn note(&mut self, key: Key, pressed: bool) {
        let bit = match key {
            Key::ShiftRight => Mods::SHIFT_RIGHT,
            Key::ControlRight => Mods::CTRL_RIGHT,
            Key::AltRight => Mods::ALT_RIGHT,
            Key::MetaRight => Mods::SUPER_RIGHT,
            _ => return,
        };
        if pressed {
            self.0 |= bit.bits();
        } else {
            self.0 &= !bit.bits();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0 = 0;
    }
}

pub(crate) fn mods_of(state: gdk::ModifierType, right: RightSide) -> Mods {
    let mut bits = 0;
    for (mask, mod_bit, side) in [
        (gdk::ModifierType::SHIFT_MASK, Mods::SHIFT, Mods::SHIFT_RIGHT),
        (gdk::ModifierType::CONTROL_MASK, Mods::CTRL, Mods::CTRL_RIGHT),
        (gdk::ModifierType::ALT_MASK, Mods::ALT, Mods::ALT_RIGHT),
        (gdk::ModifierType::SUPER_MASK, Mods::SUPER, Mods::SUPER_RIGHT),
    ] {
        if state.contains(mask) {
            bits |= mod_bit.bits() | (right.0 & side.bits());
        }
    }
    if state.contains(gdk::ModifierType::LOCK_MASK) {
        bits |= Mods::CAPS_LOCK.bits();
    }
    Mods::from_bits(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_keycode_maps_to_a_key_and_the_table_is_sorted() {
        assert!(XKB_KEYS.windows(2).all(|pair| pair[0].0 < pair[1].0));
        for (code, key) in XKB_KEYS {
            assert_eq!(key_of(u32::from(*code)), *key);
            assert_ne!(*key, Key::Unidentified);
        }
        assert_eq!(key_of(0), Key::Unidentified);
        assert_eq!(key_of(u32::MAX), Key::Unidentified);
    }

    #[test]
    fn the_us_layout_keys_land_on_their_codes() {
        assert_eq!(key_of(0x26), Key::A);
        assert_eq!(key_of(0x30), Key::Quote);
        assert_eq!(key_of(0x31), Key::Backquote);
        assert_eq!(key_of(0x19), Key::W);
        assert_eq!(key_of(0x24), Key::Enter);
        assert_eq!(key_of(0x17), Key::Tab);
    }

    #[test]
    fn a_right_modifier_counts_only_while_held() {
        let mut right = RightSide::default();
        right.note(Key::ControlRight, true);
        let held = mods_of(gdk::ModifierType::CONTROL_MASK, right);
        assert!(held.contains(Mods::CTRL) && held.contains(Mods::CTRL_RIGHT));
        right.note(Key::ControlRight, false);
        let left = mods_of(gdk::ModifierType::CONTROL_MASK, right);
        assert!(left.contains(Mods::CTRL) && !left.contains(Mods::CTRL_RIGHT));
        assert!(!mods_of(gdk::ModifierType::empty(), right).contains(Mods::CTRL));
    }
}
