use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;
use std::time::Instant;

use ghostty_vt_sys::{
    GHOSTTY_COLOR_SCHEME_DARK, GHOSTTY_COLOR_SCHEME_LIGHT, GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_DATA_PWD,
    GHOSTTY_TERMINAL_DATA_TITLE, GHOSTTY_TERMINAL_OPT_BELL, GHOSTTY_TERMINAL_OPT_COLOR_SCHEME,
    GHOSTTY_TERMINAL_OPT_PWD_CHANGED, GHOSTTY_TERMINAL_OPT_RENDER_HOLD, GHOSTTY_TERMINAL_OPT_RESET,
    GHOSTTY_TERMINAL_OPT_SIZE, GHOSTTY_TERMINAL_OPT_TITLE_CHANGED, GHOSTTY_TERMINAL_OPT_USERDATA,
    GHOSTTY_TERMINAL_OPT_WRITE_PTY, GhosttyColorScheme, GhosttySizeReportSize, GhosttyString, GhosttyTerminal,
    GhosttyTerminalBellFn, GhosttyTerminalColorSchemeFn, GhosttyTerminalData, GhosttyTerminalPwdChangedFn,
    GhosttyTerminalRenderHoldFn, GhosttyTerminalResetFn, GhosttyTerminalSizeFn, GhosttyTerminalTitleChangedFn,
    GhosttyTerminalWritePtyFn, ghostty_terminal_get, ghostty_terminal_set,
};

use super::error::{VtError, check};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    WritePty(Vec<u8>),
    Title(String),
    // The raw OSC 7 URI, or the bare path OSC 9 and OSC 1337 send; the app decodes it.
    WorkingDirectory(String),
    Bell,
    RenderHold(bool),
    Reset,
}

pub(super) struct Shared {
    pub(super) effects: Vec<Effect>,
    pub(super) size: GhosttySizeReportSize,
    pub(super) dark: Option<bool>,
    pub(super) held_since: Option<Instant>,
}

impl Shared {
    pub(super) fn new(cols: u16, rows: u16) -> Self {
        Self {
            effects: Vec::new(),
            size: GhosttySizeReportSize {
                rows,
                columns: cols,
                cell_width: 0,
                cell_height: 0,
            },
            dark: None,
            held_since: None,
        }
    }

    fn write_pty(&mut self, bytes: &[u8]) {
        if let Some(Effect::WritePty(pending)) = self.effects.last_mut() {
            pending.extend_from_slice(bytes);
        } else {
            self.effects.push(Effect::WritePty(bytes.to_vec()));
        }
    }
}

// Checks each callback against the option's typedef, then passes it as the pointer itself.
macro_rules! callback {
    ($typedef:ty, $function:expr) => {{
        let typed: $typedef = Some($function);
        typed.map_or(std::ptr::null(), |function| function as *const c_void)
    }};
}

// Clipboard read and write stay unset: OSC 52 is out of v1, so the library ignores reads and drops writes.
// Desktop notifications stay unset: a program in the shell must not raise system notifications in v1.
pub(super) fn register(raw: GhosttyTerminal, shared: *mut Shared) -> Result<(), VtError> {
    let options = [
        (GHOSTTY_TERMINAL_OPT_USERDATA, shared.cast_const().cast::<c_void>()),
        (
            GHOSTTY_TERMINAL_OPT_WRITE_PTY,
            callback!(GhosttyTerminalWritePtyFn, on_write_pty),
        ),
        (GHOSTTY_TERMINAL_OPT_BELL, callback!(GhosttyTerminalBellFn, on_bell)),
        (
            GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
            callback!(GhosttyTerminalTitleChangedFn, on_title),
        ),
        (
            GHOSTTY_TERMINAL_OPT_PWD_CHANGED,
            callback!(GhosttyTerminalPwdChangedFn, on_pwd),
        ),
        (GHOSTTY_TERMINAL_OPT_SIZE, callback!(GhosttyTerminalSizeFn, on_size)),
        (
            GHOSTTY_TERMINAL_OPT_COLOR_SCHEME,
            callback!(GhosttyTerminalColorSchemeFn, on_color_scheme),
        ),
        (
            GHOSTTY_TERMINAL_OPT_RENDER_HOLD,
            callback!(GhosttyTerminalRenderHoldFn, on_render_hold),
        ),
        (GHOSTTY_TERMINAL_OPT_RESET, callback!(GhosttyTerminalResetFn, on_reset)),
    ];
    for (option, value) in options {
        // SAFETY: the terminal is live, Shared outlives it, and each value has the type its option names.
        check("ghostty_terminal_set", unsafe {
            ghostty_terminal_set(raw, option, value)
        })?;
    }
    Ok(())
}

fn with_shared(userdata: *mut c_void, body: impl FnOnce(&mut Shared)) {
    if userdata.is_null() {
        return;
    }
    // A panic must not unwind into the library; losing one effect is the lesser harm.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: userdata is the terminal's Shared, and no other reference to it is live while the library runs.
        let shared = unsafe { &mut *userdata.cast::<Shared>() };
        body(shared);
    }));
}

fn read_string(raw: GhosttyTerminal, data: GhosttyTerminalData) -> String {
    let mut value = GhosttyString {
        ptr: null_mut::<u8>().cast_const(),
        len: 0,
    };
    // SAFETY: the data key writes a GhosttyString borrowed until the next mutating call, which cannot run here.
    let result = unsafe { ghostty_terminal_get(raw, data, (&raw mut value).cast()) };
    if result != GHOSTTY_SUCCESS || value.ptr.is_null() || value.len == 0 {
        return String::new();
    }
    // SAFETY: the library vouches for ptr and len until the next mutating call.
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
    String::from_utf8_lossy(bytes).into_owned()
}

unsafe extern "C" fn on_write_pty(_raw: GhosttyTerminal, userdata: *mut c_void, data: *const u8, len: usize) {
    if data.is_null() || len == 0 {
        return;
    }
    with_shared(userdata, |shared| {
        // SAFETY: the library vouches for data and len for the duration of the call.
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        shared.write_pty(bytes);
    });
}

unsafe extern "C" fn on_bell(_raw: GhosttyTerminal, userdata: *mut c_void) {
    with_shared(userdata, |shared| shared.effects.push(Effect::Bell));
}

unsafe extern "C" fn on_title(raw: GhosttyTerminal, userdata: *mut c_void) {
    with_shared(userdata, |shared| {
        shared
            .effects
            .push(Effect::Title(read_string(raw, GHOSTTY_TERMINAL_DATA_TITLE)));
    });
}

unsafe extern "C" fn on_pwd(raw: GhosttyTerminal, userdata: *mut c_void) {
    with_shared(userdata, |shared| {
        shared
            .effects
            .push(Effect::WorkingDirectory(read_string(raw, GHOSTTY_TERMINAL_DATA_PWD)));
    });
}

unsafe extern "C" fn on_size(_raw: GhosttyTerminal, userdata: *mut c_void, out: *mut GhosttySizeReportSize) -> bool {
    let mut answered = false;
    with_shared(userdata, |shared| {
        if out.is_null() || shared.size.cell_width == 0 || shared.size.cell_height == 0 {
            return;
        }
        // SAFETY: the library passes a writable GhosttySizeReportSize for the duration of the call.
        unsafe { out.write(shared.size) };
        answered = true;
    });
    answered
}

unsafe extern "C" fn on_color_scheme(
    _raw: GhosttyTerminal,
    userdata: *mut c_void,
    out: *mut GhosttyColorScheme,
) -> bool {
    let mut answered = false;
    with_shared(userdata, |shared| {
        let Some(dark) = shared.dark else { return };
        if out.is_null() {
            return;
        }
        let scheme = if dark {
            GHOSTTY_COLOR_SCHEME_DARK
        } else {
            GHOSTTY_COLOR_SCHEME_LIGHT
        };
        // SAFETY: the library passes a writable GhosttyColorScheme for the duration of the call.
        unsafe { out.write(scheme) };
        answered = true;
    });
    answered
}

unsafe extern "C" fn on_render_hold(_raw: GhosttyTerminal, userdata: *mut c_void, held: bool) {
    with_shared(userdata, |shared| {
        shared.held_since = held.then(Instant::now);
        shared.effects.push(Effect::RenderHold(held));
    });
}

unsafe extern "C" fn on_reset(_raw: GhosttyTerminal, userdata: *mut c_void) {
    with_shared(userdata, |shared| shared.effects.push(Effect::Reset));
}
