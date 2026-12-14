use ghostty_vt_sys::{
    GHOSTTY_FOCUS_GAINED, GHOSTTY_FOCUS_LOST, GHOSTTY_MOUSE_ACTION_MOTION, GHOSTTY_MOUSE_ACTION_PRESS,
    GHOSTTY_MOUSE_ACTION_RELEASE, GHOSTTY_MOUSE_BUTTON_EIGHT, GHOSTTY_MOUSE_BUTTON_ELEVEN, GHOSTTY_MOUSE_BUTTON_FIVE,
    GHOSTTY_MOUSE_BUTTON_FOUR, GHOSTTY_MOUSE_BUTTON_LEFT, GHOSTTY_MOUSE_BUTTON_MIDDLE, GHOSTTY_MOUSE_BUTTON_NINE,
    GHOSTTY_MOUSE_BUTTON_RIGHT, GHOSTTY_MOUSE_BUTTON_SEVEN, GHOSTTY_MOUSE_BUTTON_SIX, GHOSTTY_MOUSE_BUTTON_TEN,
    GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, GHOSTTY_OUT_OF_SPACE,
    GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, GhosttyMouseAction, GhosttyMouseButton,
    GhosttyMouseEncoderSize, GhosttyMousePosition, ghostty_focus_encode, ghostty_mouse_encoder_encode,
    ghostty_mouse_encoder_set, ghostty_mouse_encoder_set_from_terminal, ghostty_mouse_event_clear_button,
    ghostty_mouse_event_set_action, ghostty_mouse_event_set_button, ghostty_mouse_event_set_mods,
    ghostty_mouse_event_set_position, sized_init,
};

use super::{Mode, Mods, Terminal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    // Four to Seven are the wheel: up, down, left, right.
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Eleven,
}

impl MouseButton {
    const fn raw(self) -> GhosttyMouseButton {
        match self {
            Self::Left => GHOSTTY_MOUSE_BUTTON_LEFT,
            Self::Right => GHOSTTY_MOUSE_BUTTON_RIGHT,
            Self::Middle => GHOSTTY_MOUSE_BUTTON_MIDDLE,
            Self::Four => GHOSTTY_MOUSE_BUTTON_FOUR,
            Self::Five => GHOSTTY_MOUSE_BUTTON_FIVE,
            Self::Six => GHOSTTY_MOUSE_BUTTON_SIX,
            Self::Seven => GHOSTTY_MOUSE_BUTTON_SEVEN,
            Self::Eight => GHOSTTY_MOUSE_BUTTON_EIGHT,
            Self::Nine => GHOSTTY_MOUSE_BUTTON_NINE,
            Self::Ten => GHOSTTY_MOUSE_BUTTON_TEN,
            Self::Eleven => GHOSTTY_MOUSE_BUTTON_ELEVEN,
        }
    }

    // Wheel buttons never get a release, so they never count as held.
    const fn held_bit(self) -> u16 {
        match self {
            Self::Four | Self::Five | Self::Six | Self::Seven => 0,
            other => 1 << other.raw(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouseEvent {
    pub action: MouseAction,
    // None for motion with no button held.
    pub button: Option<MouseButton>,
    pub mods: Mods,
    pub x_px: f32,
    pub y_px: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SurfaceSize {
    pub width_px: u32,
    pub height_px: u32,
    pub cell_width_px: u32,
    pub cell_height_px: u32,
    pub padding_top_px: u32,
    pub padding_bottom_px: u32,
    pub padding_left_px: u32,
    pub padding_right_px: u32,
}

impl Terminal {
    pub fn mouse_tracking(&self) -> bool {
        // SAFETY: MOUSE_TRACKING writes a bool.
        unsafe { self.get_or(GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, false) }
    }

    pub fn encode_mouse(&mut self, event: &MouseEvent, surface: SurfaceSize) -> Vec<u8> {
        if let Some(button) = event.button {
            match event.action {
                MouseAction::Press => self.buttons |= button.held_bit(),
                MouseAction::Release => self.buttons &= !button.held_bit(),
                MouseAction::Motion => {}
            }
        }
        if !self.mouse_tracking() || surface.cell_width_px == 0 || surface.cell_height_px == 0 {
            return Vec::new();
        }
        let mut size: GhosttyMouseEncoderSize = sized_init();
        size.screen_width = surface.width_px;
        size.screen_height = surface.height_px;
        size.cell_width = surface.cell_width_px;
        size.cell_height = surface.cell_height_px;
        size.padding_top = surface.padding_top_px;
        size.padding_bottom = surface.padding_bottom_px;
        size.padding_left = surface.padding_left_px;
        size.padding_right = surface.padding_right_px;
        let any_pressed = self.buttons != 0;
        let action: GhosttyMouseAction = match event.action {
            MouseAction::Press => GHOSTTY_MOUSE_ACTION_PRESS,
            MouseAction::Release => GHOSTTY_MOUSE_ACTION_RELEASE,
            MouseAction::Motion => GHOSTTY_MOUSE_ACTION_MOTION,
        };
        // SAFETY: the encoder, event and terminal are live, and each option value has its documented type.
        unsafe {
            ghostty_mouse_encoder_set_from_terminal(self.mouse_encoder, self.raw);
            ghostty_mouse_encoder_set(
                self.mouse_encoder,
                GHOSTTY_MOUSE_ENCODER_OPT_SIZE,
                (&raw const size).cast(),
            );
            ghostty_mouse_encoder_set(
                self.mouse_encoder,
                GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED,
                (&raw const any_pressed).cast(),
            );
            ghostty_mouse_event_set_action(self.mouse_event, action);
            match event.button {
                Some(button) => ghostty_mouse_event_set_button(self.mouse_event, button.raw()),
                None => ghostty_mouse_event_clear_button(self.mouse_event),
            };
            ghostty_mouse_event_set_mods(self.mouse_event, event.mods.bits());
            ghostty_mouse_event_set_position(
                self.mouse_event,
                GhosttyMousePosition {
                    x: event.x_px,
                    y: event.y_px,
                },
            );
        }
        encode_with(|buf, len, written| {
            // SAFETY: the encoder and event are live, and encode_with passes a buffer valid for len bytes.
            unsafe { ghostty_mouse_encoder_encode(self.mouse_encoder, self.mouse_event, buf, len, written) }
        })
    }

    pub fn encode_focus(&self, gained: bool) -> Vec<u8> {
        if !self.mode(Mode::FocusEvents) {
            return Vec::new();
        }
        let event = if gained {
            GHOSTTY_FOCUS_GAINED
        } else {
            GHOSTTY_FOCUS_LOST
        };
        // SAFETY: encode_with passes a buffer valid for len bytes and a valid out pointer.
        encode_with(|buf, len, written| unsafe { ghostty_focus_encode(event, buf, len, written) })
    }
}

// The output-buffer convention every encoder follows: try a stack buffer, retry once at the size it asks for.
pub(super) fn encode_with(mut encode: impl FnMut(*mut u8, usize, &mut usize) -> i32) -> Vec<u8> {
    let mut buf = [0u8; 128];
    let mut written = 0;
    match encode(buf.as_mut_ptr(), buf.len(), &mut written) {
        GHOSTTY_SUCCESS => buf.get(..written).map(<[u8]>::to_vec).unwrap_or_default(),
        GHOSTTY_OUT_OF_SPACE => {
            let mut big = vec![0u8; written];
            if encode(big.as_mut_ptr(), big.len(), &mut written) == GHOSTTY_SUCCESS {
                big.truncate(written);
                big
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}
