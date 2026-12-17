use super::{Session, SessionError};
use crate::vt::{ClipboardTargets, Effect, KeyEvent, KeyOptions, MouseEvent, SurfaceSize};

// The most a single paste sends; a larger one is refused rather than queued.
pub const PASTE_LIMIT: usize = 4 * 1024 * 1024;

impl Session {
    // Text an input method committed, sent as it is.
    pub fn write_text(&self, text: &str) -> bool {
        self.typed(self.inner().send(text.as_bytes().to_vec()))
    }

    // True when the key produced bytes for the program.
    pub fn key(&self, event: &KeyEvent) -> bool {
        if self.is_closed() {
            return false;
        }
        let bytes = self.inner().locked(false, |screen| {
            let options = key_options(screen.key_options, &screen.terminal);
            screen.terminal.encode_key(event, options)
        });
        self.typed(self.inner().send(bytes))
    }

    // True when the program tracks the mouse and the event produced bytes for it.
    pub fn mouse(&self, event: &MouseEvent, surface: SurfaceSize) -> bool {
        if self.is_closed() {
            return false;
        }
        let bytes = self
            .inner()
            .locked(false, |screen| screen.terminal.encode_mouse(event, surface));
        self.inner().send(bytes)
    }

    // True when the program asked for focus reports and one was sent.
    pub fn focus(&self, gained: bool) -> bool {
        if self.is_closed() {
            return false;
        }
        let bytes = self.inner().locked(false, |screen| {
            screen.terminal.set_focused(gained);
            screen.terminal.encode_focus(gained)
        });
        self.inner().send(bytes)
    }

    // An app that puts a program's clipboard writes on a clipboard says which; until then each is refused as unsupported.
    pub fn accept_clipboard_writes(&self, targets: ClipboardTargets) {
        self.inner()
            .locked(false, |screen| screen.terminal.set_clipboard_targets(targets));
    }

    // The terminal decides what is unsafe for its current modes; `allow_unsafe` is the user's confirmation.
    pub fn paste(&self, text: &str, allow_unsafe: bool) -> Result<(), SessionError> {
        if self.is_closed() || self.exit_status().is_some() {
            return Err(SessionError::Closed);
        }
        if text.len() > PASTE_LIMIT {
            return Err(SessionError::PasteTooLarge {
                len: text.len(),
                limit: PASTE_LIMIT,
            });
        }
        let inner = self.inner();
        let (pasted, effects) = {
            let mut screen = inner.screen();
            let pasted = screen.terminal.paste(text, allow_unsafe);
            (pasted, inner.take_effects(&mut screen))
        };
        let mut bytes = Vec::new();
        let mut rest = Vec::new();
        for effect in effects {
            match effect {
                Effect::WritePty(written) => bytes.extend_from_slice(&written),
                other => rest.push(other),
            }
        }
        inner.apply(rest, false);
        pasted?;
        if bytes.is_empty() {
            return Ok(());
        }
        inner.send_paste(bytes)?;
        inner.note_input();
        Ok(())
    }

    fn typed(&self, sent: bool) -> bool {
        if sent {
            self.inner().note_input();
        }
        sent
    }

    pub fn set_key_options(&self, options: KeyOptions) {
        self.inner().screen().key_options = options;
    }

    pub fn key_options(&self) -> KeyOptions {
        self.inner().screen().key_options
    }
}

// ConPTY turns mode 9001 on for good and reads keys only in that encoding.
#[cfg(windows)]
fn key_options(mut options: KeyOptions, terminal: &crate::vt::Terminal) -> KeyOptions {
    options.win32_input |= terminal.mode(crate::vt::Mode::Win32Input);
    options
}

#[cfg(not(windows))]
fn key_options(options: KeyOptions, _terminal: &crate::vt::Terminal) -> KeyOptions {
    options
}
