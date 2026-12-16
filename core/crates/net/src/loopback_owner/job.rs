use std::io;
use std::net::SocketAddrV4;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::{FALSE, FILETIME};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use super::tcp_table;

// A pid the table names passes to a new process once its own exits, and the row keeps naming it while the socket lives
// on in a process it was shared with. So the row is read again with the handle open, and a process that started after
// the socket was bound did not bind it.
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
    let Some((owner, bound)) = tcp_table::owner_bound(&tcp_table::connections_bound()?, peer, local) else {
        return Ok(false);
    };
    if owner != pid || bound_before_start(bound, started(&process)?) {
        return Ok(false);
    }
    let mut member = FALSE;
    // SAFETY: both handles stay open for the call, and `member` is a local it writes.
    if unsafe { IsProcessInJob(process.as_raw_handle(), job.as_raw_handle(), &raw mut member) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(member != FALSE)
}

// Both FILETIMEs. A row without a time leaves the pid's second read to stand alone.
fn bound_before_start(bound: i64, started: i64) -> bool {
    bound != 0 && bound < started
}

fn started(process: &OwnedHandle) -> io::Result<i64> {
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the handle is open for the call, and each pointer is a local it writes.
    let read = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime)).cast_signed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_started_after_the_socket_was_bound_did_not_bind_it() {
        assert!(bound_before_start(100, 101));
        assert!(!bound_before_start(101, 100));
        assert!(!bound_before_start(100, 100));
        assert!(
            !bound_before_start(0, 100),
            "a row without a time refuses nothing on its own"
        );
    }
}
