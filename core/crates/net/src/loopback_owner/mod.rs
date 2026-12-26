use std::io;
use std::net::{SocketAddr, SocketAddrV4};
#[cfg(windows)]
use std::os::windows::io::BorrowedHandle;

#[cfg(windows)]
mod job;
#[cfg(target_vendor = "apple")]
mod own_sockets;
#[cfg(any(target_os = "linux", test))]
mod proc_net_tcp;
#[cfg(target_os = "linux")]
mod process_tree;
#[cfg(any(windows, test))]
mod tcp_table;
#[cfg(windows)]
mod token_user;

// Ours is this user's on Linux, the owner its socket table records, and this process's on Windows and Apple's
// systems. Blocks.
pub fn loopback_peer_is_ours(peer: SocketAddr, local: SocketAddr) -> io::Result<bool> {
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return Ok(false);
    };
    owned_here(peer, local)
}

// Run by this user, whatever the process: Linux's socket uid, or the Windows owning process's token user. Blocks.
pub fn loopback_peer_is_this_user(peer: SocketAddr, local: SocketAddr) -> io::Result<bool> {
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return Ok(false);
    };
    this_users(peer, local)
}

// This user's, and held by `pid` or a process it started: one program's own connection. Only Linux names the
// process that holds a loopback socket and the processes it started. Blocks.
pub fn loopback_peer_is_process(peer: SocketAddr, local: SocketAddr, pid: u32) -> io::Result<bool> {
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return Ok(false);
    };
    held_by(peer, local, pid)
}

#[cfg(target_os = "linux")]
fn held_by(peer: SocketAddrV4, local: SocketAddrV4, pid: u32) -> io::Result<bool> {
    let table = std::fs::read_to_string("/proc/net/tcp")?;
    match proc_net_tcp::socket(&table, peer, local) {
        Some((uid, inode)) if uid == rustix::process::getuid().as_raw() => process_tree::holds_socket(pid, inode),
        _ => Ok(false),
    }
}

#[cfg(not(target_os = "linux"))]
fn held_by(_peer: SocketAddrV4, _local: SocketAddrV4, _pid: u32) -> io::Result<bool> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "only Linux names the processes that hold a loopback connection",
    ))
}

// A process this user may not open, as another user's, is not this user's. Blocks.
#[cfg(windows)]
pub fn process_runs_as_this_user(pid: u32) -> io::Result<bool> {
    token_user::runs_as_this_user(pid)
}

// The process at the other end of a loopback connection, by GetExtendedTcpTable; None when no row names it. Blocks.
#[cfg(windows)]
pub fn loopback_peer_process(peer: SocketAddr, local: SocketAddr) -> io::Result<Option<u32>> {
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return Ok(None);
    };
    Ok(tcp_table::owner(&tcp_table::connections()?, peer, local))
}

// The process at the other end of a loopback connection runs in `job`, such as the job a terminal starts its program
// in, with everything that program starts. Blocks.
#[cfg(windows)]
pub fn loopback_peer_in_job(peer: SocketAddr, local: SocketAddr, job: BorrowedHandle<'_>) -> io::Result<bool> {
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return Ok(false);
    };
    job::peer_in_job(peer, local, job)
}

#[cfg(target_os = "linux")]
fn this_users(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    owned_here(peer, local)
}

#[cfg(windows)]
fn this_users(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    match loopback_peer_process(SocketAddr::V4(peer), SocketAddr::V4(local))? {
        Some(pid) => token_user::runs_as_this_user(pid),
        None => Ok(false),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn this_users(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    owned_here(peer, local)
}

#[cfg(target_os = "linux")]
fn owned_here(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    let table = std::fs::read_to_string("/proc/net/tcp")?;
    Ok(proc_net_tcp::owner(&table, peer, local) == Some(rustix::process::getuid().as_raw()))
}

#[cfg(windows)]
fn owned_here(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    let table = tcp_table::connections()?;
    Ok(tcp_table::owner(&table, peer, local) == Some(std::process::id()))
}

#[cfg(target_vendor = "apple")]
fn owned_here(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    own_sockets::holds(peer, local)
}

#[cfg(not(any(target_os = "linux", windows, target_vendor = "apple")))]
fn owned_here(_peer: SocketAddrV4, _local: SocketAddrV4) -> io::Result<bool> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this system names no owner of a loopback connection",
    ))
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[cfg(any(target_os = "linux", windows, target_vendor = "apple"))]
    #[test]
    fn a_connection_this_process_opens_is_its_own() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (_server, peer) = listener.accept().unwrap();

        assert!(loopback_peer_is_ours(peer, listener.local_addr().unwrap()).unwrap());
        drop(client);
    }

    // The command line's question: the server's end, before the server accepts it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_connection_waiting_to_be_accepted_is_its_own() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();

        assert!(loopback_peer_is_ours(client.peer_addr().unwrap(), client.local_addr().unwrap()).unwrap());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_connection_another_process_opens_is_not_ours() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let local = listener.local_addr().unwrap();
        let mut other = netcat(local.port());
        let (_server, peer) = listener.accept().unwrap();

        let ours = loopback_peer_is_ours(peer, local).unwrap();

        let _ = other.kill();
        let _ = other.wait();
        assert!(!ours);
    }

    #[cfg(target_vendor = "apple")]
    #[expect(clippy::disallowed_methods, reason = "a test child that runs nothing of the user's")]
    fn netcat(port: u16) -> std::process::Child {
        std::process::Command::new("/usr/bin/nc")
            .args(["127.0.0.1", &port.to_string()])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    // The client's end, as a server checks it, and the server's before it accepts, as the command line checks it.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn both_ends_of_a_connection_this_process_opens_are_this_users() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();

        assert!(loopback_peer_is_this_user(client.peer_addr().unwrap(), client.local_addr().unwrap()).unwrap());
        let (_server, peer) = listener.accept().unwrap();
        assert!(loopback_peer_is_this_user(peer, listener.local_addr().unwrap()).unwrap());
        drop(client);
    }

    // The command line's question on Windows: which process listens, before it accepts.
    #[cfg(windows)]
    #[test]
    fn the_listening_end_names_this_process_before_it_accepts() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();

        let owner = loopback_peer_process(client.peer_addr().unwrap(), client.local_addr().unwrap()).unwrap();

        assert_eq!(owner, Some(std::process::id()));
        drop(client);
    }

    // A job of its own, so the test's process joins no job another test reads.
    #[cfg(windows)]
    fn job() -> std::os::windows::io::OwnedHandle {
        use std::os::windows::io::FromRawHandle;

        // SAFETY: no attributes and no name; a null result is checked before use.
        let job =
            unsafe { windows_sys::Win32::System::JobObjects::CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        assert!(!job.is_null(), "{}", io::Error::last_os_error());
        // SAFETY: just created and owned by nothing else.
        unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(job) }
    }

    #[cfg(windows)]
    #[test]
    fn a_connection_a_process_of_the_job_opened_is_in_the_job_and_no_other_one() {
        use std::os::windows::io::{AsHandle, AsRawHandle};

        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        let ours = job();
        let other = job();
        // SAFETY: the job handle is open, and the pseudo handle needs no close.
        let assigned = unsafe { AssignProcessToJobObject(ours.as_raw_handle(), GetCurrentProcess()) };
        assert_ne!(assigned, 0, "{}", io::Error::last_os_error());
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (_server, peer) = listener.accept().unwrap();
        let local = listener.local_addr().unwrap();

        assert!(loopback_peer_in_job(peer, local, ours.as_handle()).unwrap());
        assert!(!loopback_peer_in_job(peer, local, other.as_handle()).unwrap());
        drop(client);
    }

    #[cfg(windows)]
    #[test]
    fn a_peer_no_table_lists_is_in_no_job() {
        use std::os::windows::io::AsHandle;

        let peer = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 7));

        assert!(!loopback_peer_in_job(peer, local, job().as_handle()).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[expect(clippy::disallowed_methods, reason = "a test child that runs nothing of the user's")]
    fn sleeper() -> std::process::Child {
        std::process::Command::new("sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_connection_is_its_holders_and_no_other_processs() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (_server, peer) = listener.accept().unwrap();
        let local = listener.local_addr().unwrap();
        let mut other = sleeper();

        let ours = loopback_peer_is_process(peer, local, std::process::id()).unwrap();
        let others = loopback_peer_is_process(peer, local, other.id()).unwrap();
        let unknown = loopback_peer_is_process(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), local, std::process::id());

        let _ = other.kill();
        let _ = other.wait();
        drop(client);
        assert!(ours);
        assert!(!others);
        assert!(!unknown.unwrap());
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn only_linux_names_a_connections_process() {
        let peer = SocketAddr::from((Ipv4Addr::LOCALHOST, 50_000));
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 8080));

        let error = loopback_peer_is_process(peer, local, std::process::id()).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_peer_no_table_lists_is_not_this_users() {
        let peer = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 7));

        assert!(!loopback_peer_is_this_user(peer, local).unwrap());
    }

    #[cfg(not(any(target_os = "linux", windows, target_vendor = "apple")))]
    #[test]
    fn other_systems_name_no_owner() {
        let peer = SocketAddr::from((Ipv4Addr::LOCALHOST, 50_000));
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 8080));

        let error = loopback_peer_is_ours(peer, local).unwrap_err();
        let user = loopback_peer_is_this_user(peer, local).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(user.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn an_ipv6_peer_is_never_ours() {
        let peer = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, 50_000));
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 8080));

        assert!(!loopback_peer_is_ours(peer, local).unwrap());
        assert!(!loopback_peer_is_this_user(peer, local).unwrap());
        assert!(!loopback_peer_is_process(peer, local, std::process::id()).unwrap());
    }
}
