use std::io;
use std::net::SocketAddrV4;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::FALSE;
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use super::tcp_table;

// A pid the table names can pass to a new process once its own exits, but never while a handle to it is open, so the
// row is read again after the open: a pid it still names is the handle's process.
pub(super) fn peer_in_job(peer: SocketAddrV4, local: SocketAddrV4, job: BorrowedHandle<'_>) -> io::Result<bool> {
    let Some(pid) = tcp_table::owner(&tcp_table::connections()?, peer, local) else {
        return Ok(false);
    };
    // SAFETY: no handle is inherited; a null result is checked before use.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
    if process.is_null() {
        // Gone, or not this user's to open, and so started by none of the job's processes.
        return Ok(false);
    }
    // SAFETY: just opened, and owned by nothing else.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    if tcp_table::owner(&tcp_table::connections()?, peer, local) != Some(pid) {
        return Ok(false);
    }
    let mut member = FALSE;
    // SAFETY: both handles stay open for the call, and `member` is a local it writes.
    if unsafe { IsProcessInJob(process.as_raw_handle(), job.as_raw_handle(), &raw mut member) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(member != FALSE)
}
