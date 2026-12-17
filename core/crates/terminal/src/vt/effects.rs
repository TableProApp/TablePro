use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use ghostty_vt_sys::{
    GHOSTTY_CLIPBOARD_LOCATION_STANDARD, GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED, GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS,
    GHOSTTY_CLIPBOARD_WRITE_RESULT_UNSUPPORTED, GHOSTTY_COLOR_SCHEME_DARK, GHOSTTY_COLOR_SCHEME_LIGHT,
    GHOSTTY_SEMANTIC_PROMPT_OUTPUT_START, GHOSTTY_SEMANTIC_PROMPT_PROMPT_START, GHOSTTY_SUCCESS,
    GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, GHOSTTY_TERMINAL_DATA_PWD, GHOSTTY_TERMINAL_DATA_TITLE,
    GHOSTTY_TERMINAL_OPT_BELL, GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE, GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE_MAX_BYTES,
    GHOSTTY_TERMINAL_OPT_COLOR_SCHEME, GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION, GHOSTTY_TERMINAL_OPT_PWD_CHANGED,
    GHOSTTY_TERMINAL_OPT_RENDER_HOLD, GHOSTTY_TERMINAL_OPT_RESET, GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT,
    GHOSTTY_TERMINAL_OPT_SIZE, GHOSTTY_TERMINAL_OPT_TITLE_CHANGED, GHOSTTY_TERMINAL_OPT_USERDATA,
    GHOSTTY_TERMINAL_OPT_WRITE_PTY, GHOSTTY_TERMINAL_SCREEN_ALTERNATE, GhosttyClipboardContent, GhosttyClipboardWrite,
    GhosttyClipboardWriteReply, GhosttyClipboardWriteResult, GhosttyColorScheme, GhosttySizeReportSize, GhosttyString,
    GhosttyTerminal, GhosttyTerminalBellFn, GhosttyTerminalClipboardWriteFn, GhosttyTerminalColorSchemeFn,
    GhosttyTerminalData, GhosttyTerminalDesktopNotification, GhosttyTerminalDesktopNotificationFn,
    GhosttyTerminalPwdChangedFn, GhosttyTerminalRenderHoldFn, GhosttyTerminalResetFn, GhosttyTerminalScreen,
    GhosttyTerminalSemanticPrompt, GhosttyTerminalSemanticPromptFn, GhosttyTerminalSizeFn,
    GhosttyTerminalTitleChangedFn, GhosttyTerminalWritePtyFn, ghostty_terminal_get, ghostty_terminal_set, sized_init,
};

use super::error::{VtError, check};

// The most text one clipboard write may carry, the size of the largest paste (core ADR 0139).
pub const CLIPBOARD_LIMIT: usize = crate::session::PASTE_LIMIT;
// A program raises at most NOTIFICATION_BURST notifications in any NOTIFICATION_WINDOW; the rest are dropped.
pub const NOTIFICATION_BURST: usize = 3;
pub const NOTIFICATION_WINDOW: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct NotificationBudget {
    sent: VecDeque<Instant>,
}

impl NotificationBudget {
    pub(crate) fn admit(&mut self, now: Instant) -> bool {
        while self
            .sent
            .front()
            .is_some_and(|sent| now.saturating_duration_since(*sent) >= NOTIFICATION_WINDOW)
        {
            self.sent.pop_front();
        }
        if self.sent.len() >= NOTIFICATION_BURST {
            return false;
        }
        self.sent.push_back(now);
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    WritePty(Vec<u8>),
    Title(String),
    // The raw OSC 7 URI, or the bare path OSC 9 and OSC 1337 send; the app decodes it.
    WorkingDirectory(String),
    Bell,
    RenderHold(bool),
    Reset,
    // An OSC 52 or OSC 1337 Copy write the terminal accepted: its view had focus, the text is UTF-8 and within
    // CLIPBOARD_LIMIT. `primary` for OSC 52's primary or selection target rather than the clipboard.
    ClipboardWrite { text: String, primary: bool },
    // OSC 9 or OSC 777, control characters removed. `title` is empty for OSC 9.
    Notification { title: String, body: String },
}

// The clipboards the app puts a program's writes on. None until it says, so a program hears that a write is unsupported,
// not done, from an app that would drop it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipboardTargets {
    #[default]
    None,
    Standard,
    StandardAndPrimary,
}

impl ClipboardTargets {
    fn takes(self, primary: bool) -> bool {
        match self {
            Self::None => false,
            Self::Standard => !primary,
            Self::StandardAndPrimary => true,
        }
    }
}

// What OSC 133 has marked on the primary screen since the last full reset.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ShellMarks {
    pub(super) prompt: bool,
    // A command's output has begun, so what stands above a prompt is a command's and not the shell's greeting.
    pub(super) output: bool,
}

pub(super) struct Shared {
    pub(super) effects: Vec<Effect>,
    pub(super) size: GhosttySizeReportSize,
    pub(super) dark: Option<bool>,
    pub(super) held_since: Option<Instant>,
    // The view showing this terminal has the keyboard, as the owner last said; a clipboard write needs it.
    pub(super) focused: bool,
    pub(super) clipboard: ClipboardTargets,
    pub(super) marks: ShellMarks,
    pub(super) notifications: NotificationBudget,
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
            focused: false,
            clipboard: ClipboardTargets::None,
            marks: ShellMarks::default(),
            notifications: NotificationBudget::default(),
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

// Clipboard reads stay unset, so the library ignores OSC 52 queries and refuses OSC 5522 reads: no program reads the
// clipboard (core ADR 0139).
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
        (
            GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE,
            callback!(GhosttyTerminalClipboardWriteFn, on_clipboard_write),
        ),
        (
            GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION,
            callback!(GhosttyTerminalDesktopNotificationFn, on_notification),
        ),
        (
            GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT,
            callback!(GhosttyTerminalSemanticPromptFn, on_semantic_prompt),
        ),
    ];
    for (option, value) in options {
        // SAFETY: the terminal is live, Shared outlives it, and each value has the type its option names.
        check("ghostty_terminal_set", unsafe {
            ghostty_terminal_set(raw, option, value)
        })?;
    }
    // An OSC 5522 write buffers until it ends, so its cap bounds what a program can make the terminal hold.
    let limit = CLIPBOARD_LIMIT;
    // SAFETY: the terminal is live and the option reads a size_t.
    check("ghostty_terminal_set", unsafe {
        ghostty_terminal_set(
            raw,
            GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE_MAX_BYTES,
            (&raw const limit).cast(),
        )
    })?;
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

// The bytes a callback's argument lends, for as long as that argument is borrowed.
fn borrowed(value: &GhosttyString) -> &[u8] {
    if value.ptr.is_null() || value.len == 0 {
        return &[];
    }
    // SAFETY: the library vouches for ptr and len for the duration of the callback, which outlasts the borrow.
    unsafe { std::slice::from_raw_parts(value.ptr, value.len) }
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
    with_shared(userdata, |shared| {
        // A full reset drops the screen and the scrollback, and every prompt mark with them.
        shared.marks = ShellMarks::default();
        shared.effects.push(Effect::Reset);
    });
}

// text/plain, with or without parameters such as a charset.
fn is_plain_text(mime: &[u8]) -> bool {
    mime.split(|byte| *byte == b';')
        .next()
        .is_some_and(|essence| essence.trim_ascii().eq_ignore_ascii_case(b"text/plain"))
}

// Everything a program can choose is checked here, while the write is still open, so a refused one reaches no app.
fn accept_clipboard_write(shared: &Shared, write: &GhosttyClipboardWrite) -> Option<Effect> {
    if !shared.focused || write.contents.is_null() || write.contents_len == 0 {
        return None;
    }
    // SAFETY: the library lends `contents_len` entries at `contents` for the duration of the callback.
    let contents = unsafe { std::slice::from_raw_parts::<GhosttyClipboardContent>(write.contents, write.contents_len) };
    let text = contents
        .iter()
        .find(|content| is_plain_text(borrowed(&content.mime)))
        .map(|content| borrowed(&content.data))?;
    // A platform's text clipboard ends at a NUL, so one that holds it would be pasted cut short.
    if text.is_empty() || text.len() > CLIPBOARD_LIMIT || text.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(text).ok()?.to_owned();
    Some(Effect::ClipboardWrite {
        text,
        primary: write.location != GHOSTTY_CLIPBOARD_LOCATION_STANDARD,
    })
}

unsafe extern "C" fn on_clipboard_write(
    _raw: GhosttyTerminal,
    userdata: *mut c_void,
    write: *const GhosttyClipboardWrite,
) {
    if write.is_null() {
        return;
    }
    // SAFETY: the library lends the request for the duration of the callback.
    let write = unsafe { &*write };
    let mut result: GhosttyClipboardWriteResult = GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED;
    with_shared(userdata, |shared| {
        if !shared
            .clipboard
            .takes(write.location != GHOSTTY_CLIPBOARD_LOCATION_STANDARD)
        {
            result = GHOSTTY_CLIPBOARD_WRITE_RESULT_UNSUPPORTED;
        } else if let Some(effect) = accept_clipboard_write(shared, write) {
            shared.effects.push(effect);
            result = GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS;
        }
    });
    let Some(reply) = write.reply else { return };
    let mut answer: GhosttyClipboardWriteReply = sized_init();
    answer.result = result;
    // SAFETY: the reply belongs to this request and is called inside its callback, as the library requires.
    unsafe { reply(write, &raw const answer) };
}

// What a program sends is shown by the system, so its control characters go: DEL and the C1 set pass the parser, and
// NEL stands for a line break, so it becomes a space.
fn printable(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .filter_map(|character| match character.is_control() {
            true => character.is_whitespace().then_some(' '),
            false => Some(character),
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

unsafe extern "C" fn on_notification(
    _raw: GhosttyTerminal,
    userdata: *mut c_void,
    notification: *const GhosttyTerminalDesktopNotification,
) {
    if notification.is_null() {
        return;
    }
    // SAFETY: the library lends the request for the duration of the callback.
    let notification = unsafe { &*notification };
    let title = printable(borrowed(&notification.title));
    let body = printable(borrowed(&notification.body));
    if title.is_empty() && body.is_empty() {
        return;
    }
    with_shared(userdata, |shared| {
        if shared.notifications.admit(Instant::now()) {
            shared.effects.push(Effect::Notification { title, body });
        }
    });
}

unsafe extern "C" fn on_semantic_prompt(
    raw: GhosttyTerminal,
    userdata: *mut c_void,
    event: *const GhosttyTerminalSemanticPrompt,
) {
    if event.is_null() {
        return;
    }
    // SAFETY: the library lends the event for the duration of the callback.
    let kind = unsafe { (*event).kind };
    let mut screen: GhosttyTerminalScreen = GHOSTTY_TERMINAL_SCREEN_ALTERNATE;
    // SAFETY: the terminal is live and ACTIVE_SCREEN writes a GhosttyTerminalScreen.
    let result = unsafe { ghostty_terminal_get(raw, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, (&raw mut screen).cast()) };
    // A mark on the alternate screen goes when the program leaves it.
    if result != GHOSTTY_SUCCESS || screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE {
        return;
    }
    with_shared(userdata, |shared| match kind {
        GHOSTTY_SEMANTIC_PROMPT_PROMPT_START => shared.marks.prompt = true,
        GHOSTTY_SEMANTIC_PROMPT_OUTPUT_START => shared.marks.output = true,
        _ => {}
    });
}
