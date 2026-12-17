use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use ghostty_vt_sys::{
    GHOSTTY_CLIPBOARD_LOCATION_STANDARD, GHOSTTY_PASTE_SOURCE_CLIPBOARD, GHOSTTY_REJECTED, GhosttyMimeReader,
    GhosttyPaste, GhosttyString, GhosttyWriter, ghostty_terminal_paste, sized_init,
};

use super::Terminal;
use super::error::{PasteRefusal, check};

const TEXT_PLAIN: &[u8] = b"text/plain";

impl Terminal {
    // The library applies the safety rule for the terminal's current modes; output arrives as WritePty effects.
    pub fn paste(&mut self, text: &str, allow_unsafe: bool) -> Result<(), PasteRefusal> {
        if text.is_empty() {
            return Ok(());
        }
        let mime = GhosttyString {
            ptr: TEXT_PLAIN.as_ptr(),
            len: TEXT_PLAIN.len(),
        };
        let mut paste: GhosttyPaste = sized_init();
        paste.location = GHOSTTY_CLIPBOARD_LOCATION_STANDARD;
        paste.source = GHOSTTY_PASTE_SOURCE_CLIPBOARD;
        paste.mimes = &raw const mime;
        paste.mimes_len = 1;
        paste.reader = GhosttyMimeReader {
            read: Some(read_text),
            userdata: std::ptr::from_ref(&text).cast_mut().cast(),
        };
        paste.allow_unsafe = allow_unsafe;
        let mut pasted = false;
        // SAFETY: the terminal is live; the MIME array and the text the reader sees outlive the call.
        let result = unsafe { ghostty_terminal_paste(self.raw, &raw const paste, &mut pasted) };
        if result == GHOSTTY_REJECTED {
            return Err(PasteRefusal::Unsafe);
        }
        check("ghostty_terminal_paste", result)?;
        Ok(())
    }
}

unsafe extern "C" fn read_text(userdata: *mut c_void, _mime: GhosttyString, writer: GhosttyWriter) -> bool {
    let (Some(write), false) = (writer.write, userdata.is_null()) else {
        return false;
    };
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: userdata is the &str paste() lent for the duration of the call.
        let text = unsafe { *userdata.cast::<&str>() };
        // SAFETY: the writer is valid for this callback, and the bytes for the length given.
        unsafe { write(writer.userdata, text.as_ptr(), text.len()) }
    }))
    .unwrap_or(false)
}
