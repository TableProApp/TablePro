// ConPTY. std cannot give a child the pseudo-console attribute, so this file is the one place outside launch.rs that
// starts a process; its environment comes from the same policy as `command`'s.

use std::ffi::{CStr, OsStr, OsString, c_void};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HANDLE, HMODULE, S_OK, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
    GetModuleHandleExW, GetModuleHandleW, GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, ResumeThread,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows_sys::core::HRESULT;

use super::{CLOSE_GRACE, PtyCommand, PtyError, PtyExit, PtySize};
use crate::launch::{self, Program, ProgramError};
use crate::locate::ToolFamily;

type CreateFn = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type ResizeFn = unsafe extern "system" fn(HPCON, COORD) -> HRESULT;
type CloseFn = unsafe extern "system" fn(HPCON);
type ReleaseFn = unsafe extern "system" fn(HPCON) -> HRESULT;
type ClearFn = unsafe extern "system" fn(HPCON, i32) -> HRESULT;
type Symbol = unsafe extern "system" fn() -> isize;

// The exit code of a shell the job ends once the grace is over.
const KILLED: u32 = 1;

const SPACE: u16 = 0x20;
const TAB: u16 = 0x09;
const QUOTE: u16 = 0x22;
const BACKSLASH: u16 = 0x5c;
const EQUALS: u16 = 0x3d;

#[derive(Clone, Copy)]
struct Api {
    create: CreateFn,
    resize: ResizeFn,
    close: CloseFn,
    release: Option<ReleaseFn>,
    // Only the bundled host keeps a screen of its own that a clear has to reach.
    clear: Option<ClearFn>,
}

// The console ends once either of its pipes breaks, so each end stays open until both the reader and the writer are
// gone, as a Unix master does.
struct Ends {
    input: File,
    output: File,
}

pub(super) struct Reader(Arc<Ends>);

pub(super) struct Writer(Arc<Ends>);

pub(super) struct Control {
    pid: u32,
    shared: Arc<Shared>,
}

struct Shared {
    api: Api,
    process: OwnedHandle,
    job: OwnedHandle,
    // Taken out under the lock to close it, so a resize never reaches a closed console.
    console: Mutex<Option<HPCON>>,
    exit: Mutex<Option<PtyExit>>,
    exited: Condvar,
    closing: AtomicBool,
}

struct Started {
    process: OwnedHandle,
    job: OwnedHandle,
    pid: u32,
}

pub(super) fn spawn(command: PtyCommand, size: PtySize) -> Result<(Reader, Writer, Control), PtyError> {
    let api = api();
    let (input_read, input_write) = pipe().map_err(|error| PtyError::open(&error))?;
    let (output_read, output_write) = pipe().map_err(|error| PtyError::open(&error))?;
    let console = open_console(api, size, &input_read, &output_write).map_err(|error| PtyError::open(&error))?;
    // The console keeps its own copies of its ends.
    drop((input_read, output_write));
    let output = File::from(output_read);
    let started = match start(&command, console) {
        Ok(started) => started,
        Err(error) => {
            // With no reader left on its output the close cannot wait for one.
            drop(output);
            // SAFETY: the console was made above and nothing else holds it.
            unsafe { (api.close)(console) };
            return Err(error);
        }
    };
    if let Some(release) = api.release {
        // The console then ends with its last client, as a Unix terminal does, rather than waiting for close.
        // SAFETY: the console is open; release only changes when it ends.
        let _ = unsafe { release(console) };
    }
    let shared = Arc::new(Shared {
        api,
        process: started.process,
        job: started.job,
        console: Mutex::new(Some(console)),
        exit: Mutex::new(None),
        exited: Condvar::new(),
        closing: AtomicBool::new(false),
    });
    let watcher = Arc::clone(&shared);
    let watching = thread::Builder::new()
        .name("tablepro-pty-wait".to_owned())
        .spawn(move || watch(&watcher));
    if let Err(error) = watching {
        shared.terminate();
        drop(output);
        shared.close_console();
        return Err(PtyError::io(&error));
    }
    let ends = Arc::new(Ends {
        input: File::from(input_write),
        output,
    });
    Ok((
        Reader(Arc::clone(&ends)),
        Writer(ends),
        Control {
            pid: started.pid,
            shared,
        },
    ))
}

fn api() -> Api {
    static API: OnceLock<Api> = OnceLock::new();
    *API.get_or_init(|| {
        let bundled = bundled();
        tracing::debug!(
            host = if bundled.is_some() { "conpty.dll" } else { "kernel32" },
            "pseudo console"
        );
        bundled.unwrap_or_else(system)
    })
}

// The app ships conpty.dll beside its OpenConsole.exe. Without OpenConsole the DLL quietly falls back to the inbox
// host, so the system's functions are used then. Loaded by absolute path, never by search order.
fn bundled() -> Option<Api> {
    let folder = own_folder()?;
    let library = folder.join("conpty.dll");
    let hosts = [
        folder.join("OpenConsole.exe"),
        folder.join(host_arch()).join("OpenConsole.exe"),
    ];
    if !library.is_file() || !hosts.iter().any(|host| host.is_file()) {
        return None;
    }
    let name = wide(library.as_os_str()).ok()?;
    // SAFETY: an absolute, NUL-terminated path; the altered search path resolves the DLL's own imports from its folder.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if module.is_null() {
        tracing::warn!(error = %io::Error::last_os_error(), "conpty.dll did not load; the system's ConPTY is used");
        return None;
    }
    let create = symbol(module, c"ConptyCreatePseudoConsole")?;
    let resize = symbol(module, c"ConptyResizePseudoConsole")?;
    let close = symbol(module, c"ConptyClosePseudoConsole")?;
    let release = symbol(module, c"ConptyReleasePseudoConsole");
    let clear = symbol(module, c"ConptyClearPseudoConsole");
    // SAFETY: each symbol is conpty.h's function of the type it becomes, and the module is never unloaded.
    unsafe {
        Some(Api {
            create: std::mem::transmute::<Symbol, CreateFn>(create),
            resize: std::mem::transmute::<Symbol, ResizeFn>(resize),
            close: std::mem::transmute::<Symbol, CloseFn>(close),
            release: release.map(|release| std::mem::transmute::<Symbol, ReleaseFn>(release)),
            clear: clear.map(|clear| std::mem::transmute::<Symbol, ClearFn>(clear)),
        })
    }
}

// The folder of the module this code is linked into: the core's library beside the app, which a test host such as
// dotnet.exe is not, or a test's own executable.
fn own_folder() -> Option<PathBuf> {
    let mut module: HMODULE = null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let address = own_folder as fn() -> Option<PathBuf> as *const u16;
    // SAFETY: the address is code in this module, and an uncounted handle is never freed.
    if unsafe { GetModuleHandleExW(flags, address, &mut module) } == 0 {
        return None;
    }
    let mut name = vec![0u16; 32_768];
    let capacity = u32::try_from(name.len()).unwrap_or(u32::MAX);
    // SAFETY: the module is loaded, and the buffer holds `capacity` units.
    let written = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), capacity) };
    let written = usize::try_from(written)
        .ok()
        .filter(|written| *written > 0 && *written < name.len())?;
    let path = PathBuf::from(OsString::from_wide(name.get(..written)?));
    path.parent().map(Path::to_path_buf)
}

// ReleasePseudoConsole is looked up by name, since Windows releases before it lack it.
fn system() -> Api {
    let kernel32: Vec<u16> = "kernel32.dll".encode_utf16().chain([0]).collect();
    // SAFETY: a NUL-terminated name of a module every process has loaded.
    let module = unsafe { GetModuleHandleW(kernel32.as_ptr()) };
    let release = (!module.is_null())
        .then(|| symbol(module, c"ReleasePseudoConsole"))
        .flatten()
        // SAFETY: kernel32's ReleasePseudoConsole has the ReleaseFn signature.
        .map(|release| unsafe { std::mem::transmute::<Symbol, ReleaseFn>(release) });
    Api {
        create: CreatePseudoConsole,
        resize: ResizePseudoConsole,
        close: ClosePseudoConsole,
        release,
        clear: None,
    }
}

fn symbol(module: HMODULE, name: &CStr) -> Option<Symbol> {
    // SAFETY: the module is loaded and the name is NUL-terminated.
    unsafe { GetProcAddress(module, name.as_ptr().cast()) }
}

// The folder name the ConPTY package gives OpenConsole.exe per architecture.
fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: both pointers are to locals; without security attributes neither end is inheritable.
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreatePipe succeeded, so both are open handles nothing else owns.
    Ok(unsafe { (OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write)) })
}

// Flags 0: with PSEUDOCONSOLE_INHERIT_CURSOR the inbox host waits for a cursor report that may never come.
fn open_console(api: Api, size: PtySize, input: &OwnedHandle, output: &OwnedHandle) -> io::Result<HPCON> {
    let mut console: HPCON = 0;
    // SAFETY: both handles are open pipe ends, and the console is a local the call writes.
    let result = unsafe {
        (api.create)(
            coord(size),
            input.as_raw_handle(),
            output.as_raw_handle(),
            0,
            &mut console,
        )
    };
    if result != S_OK {
        return Err(io::Error::from_raw_os_error(result));
    }
    Ok(console)
}

fn coord(size: PtySize) -> COORD {
    let cells = |count: u16| i16::try_from(count.max(1)).unwrap_or(i16::MAX);
    COORD {
        X: cells(size.cols),
        Y: cells(size.rows),
    }
}

fn start(command: &PtyCommand, console: HPCON) -> Result<Started, PtyError> {
    let program = command.program.path();
    let spawn_failed = |error: io::Error| PtyError::spawn(program, &error);
    let application = wide(program.as_os_str()).map_err(spawn_failed)?;
    let mut line = command_line(program, command.arg0.as_deref(), &command.args).map_err(spawn_failed)?;
    let block = environment_block(variables(command)).map_err(spawn_failed)?;
    let cwd = command
        .cwd
        .as_deref()
        .map(|cwd| wide(cwd.as_os_str()))
        .transpose()
        .map_err(spawn_failed)?;
    let job = new_job().map_err(|error| PtyError::io(&error))?;
    let mut attributes = Attributes::with_console(console).map_err(|error| PtyError::io(&error))?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = u32::try_from(size_of::<STARTUPINFOEXW>()).unwrap_or(u32::MAX);
    // No standard handles of the app's: the shell's three are the console's.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = attributes.list();
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every pointer is to a live local: the NUL-terminated strings, the double-NUL-terminated environment
    // block, the startup info and its attribute list, and the information the call fills in.
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            block.as_ptr().cast::<c_void>(),
            cwd.as_ref().map_or(null(), |cwd| cwd.as_ptr()),
            &raw const startup.StartupInfo,
            &raw mut info,
        )
    };
    if created == 0 {
        return Err(spawn_failed(io::Error::last_os_error()));
    }
    // SAFETY: CreateProcessW succeeded, so both handles are open and ours.
    let (process, main_thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
        )
    };
    // Suspended until it is in the job, so nothing it starts can escape the job.
    // SAFETY: the job, process and thread handles are open.
    let running = unsafe {
        AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) != 0
            && ResumeThread(main_thread.as_raw_handle()) != u32::MAX
    };
    if !running {
        let error = io::Error::last_os_error();
        // SAFETY: the process handle is open.
        unsafe { TerminateProcess(process.as_raw_handle(), KILLED) };
        return Err(spawn_failed(error));
    }
    Ok(Started {
        process,
        job,
        pid: info.dwProcessId,
    })
}

// Closing the job's last handle, as the app's exit does, ends whatever the shell left running.
fn new_job() -> io::Result<OwnedHandle> {
    // SAFETY: no attributes and no name: an anonymous job only this handle reaches.
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just created and owned by nothing else.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let length = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(u32::MAX);
    // SAFETY: the pointer and the length are the local's own.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast::<c_void>(),
            length,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

struct Attributes {
    // usize, for the alignment of the pointers the list holds.
    buffer: Vec<usize>,
}

impl Attributes {
    fn with_console(console: HPCON) -> io::Result<Self> {
        let mut size = 0usize;
        // SAFETY: a null list only asks for the size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size) };
        let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: the buffer holds at least `size` bytes.
        if unsafe { InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), 1, 0, &mut size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = Self { buffer };
        // SAFETY: the list is initialized; this attribute takes the console handle itself as its value.
        let updated = unsafe {
            UpdateProcThreadAttribute(
                attributes.list(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            )
        };
        if updated == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(attributes)
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialized in with_console, the only way to make one.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    units.push(0);
    Ok(units)
}

// argv[0] is read up to the next quote with no escapes, so it is always quoted and may hold none; the arguments
// follow the MSVC rules the C runtime parses them by.
fn command_line(program: &Path, arg0: Option<&OsStr>, args: &[OsString]) -> io::Result<Vec<u16>> {
    let first: Vec<u16> = arg0.unwrap_or(program.as_os_str()).encode_wide().collect();
    if first.contains(&QUOTE) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut line = vec![QUOTE];
    line.extend(first);
    line.push(QUOTE);
    for arg in args {
        line.push(SPACE);
        push_argument(&mut line, arg);
    }
    if line.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    line.push(0);
    Ok(line)
}

fn push_argument(line: &mut Vec<u16>, arg: &OsStr) {
    let units: Vec<u16> = arg.encode_wide().collect();
    if !units.is_empty() && !units.iter().any(|unit| [SPACE, TAB, QUOTE].contains(unit)) {
        line.extend(units);
        return;
    }
    line.push(QUOTE);
    let mut backslashes = 0;
    for unit in units {
        if unit == BACKSLASH {
            backslashes += 1;
        } else {
            if unit == QUOTE {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(unit);
    }
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

fn variables(command: &PtyCommand) -> Vec<(OsString, OsString)> {
    let mut variables = launch::environment(command.inherit);
    for (name, value) in &command.env {
        variables.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        variables.push((name.clone(), value.clone()));
    }
    for name in &command.env_remove {
        variables.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
    }
    variables
}

// Sorted by name without regard to case, as CreateProcessW expects. A name may start with `=`, as the per-drive
// folders do, but holds no other.
fn environment_block(mut variables: Vec<(OsString, OsString)>) -> io::Result<Vec<u16>> {
    variables.sort_by_cached_key(|(name, _)| name.to_ascii_uppercase());
    let mut block = Vec::new();
    for (name, value) in variables {
        let name: Vec<u16> = name.encode_wide().collect();
        let value: Vec<u16> = value.encode_wide().collect();
        let bad_name = name.is_empty() || name.iter().skip(1).any(|unit| *unit == EQUALS);
        if bad_name || name.contains(&0) || value.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        block.extend(name);
        block.push(EQUALS);
        block.extend(value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn watch(shared: &Arc<Shared>) {
    // SAFETY: the process handle stays open for as long as `shared` lives.
    let waited = unsafe { WaitForSingleObject(shared.process.as_raw_handle(), INFINITE) };
    let mut code = 0u32;
    // SAFETY: as above, and the code is a local the call writes.
    let read = waited == WAIT_OBJECT_0 && unsafe { GetExitCodeProcess(shared.process.as_raw_handle(), &mut code) } != 0;
    *shared.lock_exit() = Some(PtyExit {
        code: read.then(|| i32::from_ne_bytes(code.to_ne_bytes())),
        signal: None,
    });
    shared.exited.notify_all();
    // Without ReleasePseudoConsole the console outlives its last client, and the reader would never end.
    if shared.api.release.is_none() {
        shared.close();
    }
}

impl Shared {
    fn lock_exit(&self) -> MutexGuard<'_, Option<PtyExit>> {
        self.exit.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        *self
            .exited
            .wait_timeout_while(self.lock_exit(), timeout, |exit| exit.is_none())
            .map_or_else(|poisoned| poisoned.into_inner().0, |(exit, _)| exit)
    }

    fn close(self: &Arc<Self>) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        let shared = Arc::clone(self);
        let closing = thread::Builder::new()
            .name("tablepro-pty-close".to_owned())
            .spawn(move || shared.shut_down());
        // Without a thread for the grace the job ends now, after which the console has no client to wait for.
        if closing.is_err() {
            self.terminate();
            self.close_console();
        }
    }

    // Before Windows 11 24H2 closing the console waits until its output is drained. The reader drains it, but the
    // close gets a thread of its own so the deadline holds even when it does not.
    fn shut_down(self: &Arc<Self>) {
        let shared = Arc::clone(self);
        let closing = thread::Builder::new()
            .name("tablepro-conpty-close".to_owned())
            .spawn(move || shared.close_console());
        if closing.is_err() {
            self.close_console();
        }
        // The shell's own end does not end the job: a descendant on a console of its own outlives both.
        let _ = self.wait_exit(CLOSE_GRACE);
        self.terminate();
    }

    fn close_console(&self) {
        let console = self.console.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(console) = console {
            // SAFETY: taken out under the lock, so nothing else uses it during or after the close.
            unsafe { (self.api.close)(console) };
        }
    }

    fn terminate(&self) {
        // SAFETY: the job handle stays open for as long as `self` lives.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), KILLED) };
    }
}

impl Reader {
    pub(super) fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match (&self.0.output).read(buf) {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(0),
            read => read,
        }
    }
}

impl Writer {
    pub(super) fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.0.input).write(buf)
    }
}

impl Control {
    // keepCursorRow, as the terminal's own clear keeps the cursor's row and moves it to the top.
    pub(super) fn clear(&self) -> bool {
        let Some(clear) = self.shared.api.clear else {
            return false;
        };
        let console = self.shared.console.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(handle) = *console else {
            return false;
        };
        // SAFETY: the console stays open while the lock is held, since close takes it out under the same lock.
        let result = unsafe { clear(handle, 1) };
        drop(console);
        if result != S_OK {
            tracing::debug!(result, "the pseudo console's host did not clear its screen");
        }
        result == S_OK
    }

    pub(super) fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        let console = self.shared.console.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(handle) = *console else {
            return Err(PtyError::resize(&io::ErrorKind::BrokenPipe.into()));
        };
        // SAFETY: the console stays open while the lock is held, since close takes it out under the same lock.
        let result = unsafe { (self.shared.api.resize)(handle, coord(size)) };
        drop(console);
        if result != S_OK {
            return Err(PtyError::resize(&io::Error::from_raw_os_error(result)));
        }
        Ok(())
    }

    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn job(&self) -> BorrowedHandle<'_> {
        self.shared.job.as_handle()
    }

    pub(super) fn job_processes(&self) -> io::Result<u32> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let length = u32::try_from(size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>()).map_err(io::Error::other)?;
        // SAFETY: the job handle stays open for as long as `self` lives, and the pointer and length are the local's own.
        let queried = unsafe {
            QueryInformationJobObject(
                self.shared.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut accounting).cast::<c_void>(),
                length,
                null_mut(),
            )
        };
        if queried == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(accounting.ActiveProcesses)
    }

    pub(super) fn close(&self) {
        self.shared.close();
    }

    pub(super) fn exit(&self) -> Option<PtyExit> {
        *self.shared.lock_exit()
    }

    pub(super) fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        self.shared.wait_exit(timeout)
    }
}

pub(super) fn default_shell() -> Result<(Program, Option<OsString>), ProgramError> {
    let folder = |name: &str| std::env::var_os(name).map(PathBuf::from);
    match Program::find(&["pwsh.exe"], ToolFamily::Other) {
        Ok(pwsh) => Ok((pwsh, None)),
        Err(missing) => [
            folder("ProgramFiles").map(|dir| dir.join(r"PowerShell\7\pwsh.exe")),
            folder("SystemRoot").map(|dir| dir.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")),
            folder("ComSpec"),
        ]
        .into_iter()
        .flatten()
        .find_map(|path| Program::absolute(path).ok())
        .map(|program| (program, None))
        .ok_or(missing),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::pty::{PtyChild, PtyControl, spawn};

    const WAIT: Duration = Duration::from_secs(10);

    fn text(units: &[u16]) -> String {
        String::from_utf16_lossy(units)
    }

    fn active_processes(control: &PtyControl) -> u32 {
        control.job_processes().expect("the job's process count")
    }

    fn settles(control: &PtyControl, done: impl Fn(u32) -> bool) -> bool {
        let deadline = Instant::now() + WAIT;
        while !done(active_processes(control)) {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(50));
        }
        true
    }

    #[test]
    fn close_ends_a_descendant_on_its_own_console_after_the_shell_exited() {
        let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| OsString::from(r"C:\Windows\System32\cmd.exe"));
        let mut command = PtyCommand::new(Program::absolute(PathBuf::from(comspec)).expect("cmd.exe"));
        command.args = ["/c", "start", "", "/min", "ping", "-n", "30", "127.0.0.1"]
            .iter()
            .map(OsString::from)
            .collect();
        let size = PtySize {
            cols: 80,
            rows: 24,
            pixel_width: 0,
            pixel_height: 0,
        };
        let Ok(PtyChild {
            mut reader,
            writer,
            control,
        }) = spawn(command, size)
        else {
            panic!("cmd.exe did not start");
        };
        let drained = thread::spawn(move || io::copy(&mut reader, &mut io::sink()));
        assert_eq!(control.wait_exit(WAIT).and_then(|exit| exit.code), Some(0));
        assert!(active_processes(&control) > 0, "ping outlives cmd.exe");

        control.close();

        assert!(
            settles(&control, |active| active == 0),
            "{} left in the job",
            active_processes(&control)
        );
        drop(writer);
        let _ = drained.join();
    }

    fn in_job(process: HANDLE, job: BorrowedHandle<'_>) -> bool {
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;

        let mut member = 0;
        // SAFETY: both handles are open for the call, and `member` is a local it writes.
        let asked = unsafe { IsProcessInJob(process, job.as_raw_handle(), &raw mut member) };
        assert_ne!(asked, 0, "{}", io::Error::last_os_error());
        member != 0
    }

    // A relay tells the program's processes from any other by this job (core ADR 0141).
    #[test]
    fn the_job_the_control_names_holds_the_program_and_not_this_process() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };

        let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| OsString::from(r"C:\Windows\System32\cmd.exe"));
        let mut command = PtyCommand::new(Program::absolute(PathBuf::from(comspec)).expect("cmd.exe"));
        command.args = ["/c", "ping", "-n", "30", "127.0.0.1"]
            .iter()
            .map(OsString::from)
            .collect();
        let size = PtySize {
            cols: 80,
            rows: 24,
            pixel_width: 0,
            pixel_height: 0,
        };
        let Ok(PtyChild {
            mut reader,
            writer,
            control,
        }) = spawn(command, size)
        else {
            panic!("cmd.exe did not start");
        };
        let drained = thread::spawn(move || io::copy(&mut reader, &mut io::sink()));
        // SAFETY: no handle is inherited; a null result is checked before use.
        let program = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, control.pid()) };
        assert!(!program.is_null(), "{}", io::Error::last_os_error());
        // SAFETY: just opened, and owned by nothing else.
        let program = unsafe { OwnedHandle::from_raw_handle(program) };

        // SAFETY: the pseudo handle needs no close.
        let this = unsafe { GetCurrentProcess() };
        assert!(in_job(program.as_raw_handle(), control.job()));
        assert!(!in_job(this, control.job()));
        control.close();
        drop(writer);
        let _ = drained.join();
    }

    #[test]
    fn arguments_are_quoted_as_the_c_runtime_reads_them() {
        let args: Vec<OsString> = [
            "plain",
            "two words",
            "",
            r#"say "hi""#,
            r"trail\",
            r"a b\",
            r#"back\"quote"#,
        ]
        .iter()
        .map(OsString::from)
        .collect();

        let line = command_line(Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe"), None, &args).expect("a line");

        assert_eq!(
            text(&line),
            "\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" plain \"two words\" \"\" \"say \\\"hi\\\"\" trail\\ \
             \"a b\\\\\" \"back\\\\\\\"quote\"\0"
        );
    }

    #[test]
    fn arg0_replaces_the_program_and_a_quote_or_nul_is_refused() {
        let line = command_line(Path::new(r"C:\Windows\System32\cmd.exe"), Some(OsStr::new("cmd")), &[]);
        let quoted = command_line(Path::new(r"C:\x.exe"), Some(OsStr::new("a\"b")), &[]);
        let nul = command_line(Path::new(r"C:\x.exe"), None, &[OsString::from("a\0b")]);

        assert_eq!(line.map(|line| text(&line)).ok().as_deref(), Some("\"cmd\"\0"));
        assert_eq!(
            quoted.map_err(|error| error.kind()).err(),
            Some(io::ErrorKind::InvalidInput)
        );
        assert_eq!(
            nul.map_err(|error| error.kind()).err(),
            Some(io::ErrorKind::InvalidInput)
        );
    }

    #[test]
    fn the_environment_block_is_sorted_without_regard_to_case_and_ends_twice() {
        let variables = vec![
            (OsString::from("b"), OsString::from("2")),
            (OsString::from("A"), OsString::from("1")),
            (OsString::from("=C:"), OsString::from(r"C:\")),
        ];

        let block = environment_block(variables).expect("a block");

        assert_eq!(text(&block), "=C:=C:\\\0A=1\0b=2\0\0");
        assert_eq!(text(&environment_block(Vec::new()).expect("a block")), "\0\0");
    }

    #[test]
    fn a_nul_or_an_equals_sign_in_a_name_is_refused() {
        let refused = |name: &str, value: &str| {
            environment_block(vec![(OsString::from(name), OsString::from(value))])
                .map_err(|error| error.kind())
                .err()
        };

        assert_eq!(refused("A=B", "1"), Some(io::ErrorKind::InvalidInput));
        assert_eq!(refused("A", "1\u{0}2"), Some(io::ErrorKind::InvalidInput));
        assert_eq!(refused("", "1"), Some(io::ErrorKind::InvalidInput));
    }

    #[test]
    fn env_replaces_a_variable_whatever_its_case_and_env_remove_drops_it() {
        let mut command =
            PtyCommand::new(Program::absolute(std::env::current_exe().expect("the test")).expect("a program"));
        command.env = vec![(OsString::from("path"), OsString::from(r"C:\tp"))];
        command.env_remove = vec![OsString::from("SYSTEMROOT")];

        let variables = variables(&command);
        let named = |wanted: &str| {
            variables
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| value.clone())
                .collect::<Vec<_>>()
        };

        assert_eq!(named("PATH"), vec![OsString::from(r"C:\tp")]);
        assert!(named("SystemRoot").is_empty());
    }
}
