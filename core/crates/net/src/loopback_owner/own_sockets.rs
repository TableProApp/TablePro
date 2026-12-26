use std::io;
use std::net::{SocketAddr, SocketAddrV4};
use std::os::fd::BorrowedFd;

use rustix::process::{Resource, getrlimit};

// kern.maxfilesperproc never goes past it on iOS, and a Mac app that raised its limit further holds nothing up there.
const MOST_DESCRIPTORS: u64 = 1 << 20;

// Apple's sandbox shows a process no socket table, only its own sockets.
pub(super) fn holds(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    let limit = getrlimit(Resource::Nofile).current.unwrap_or(MOST_DESCRIPTORS);
    let last = i32::try_from(limit.min(MOST_DESCRIPTORS)).map_err(io::Error::other)?;
    Ok((0..last).any(|descriptor| connects(descriptor, peer, local)))
}

fn connects(descriptor: i32, from: SocketAddrV4, to: SocketAddrV4) -> bool {
    // SAFETY: not -1, and only asked for its addresses: a number that is closed, or reused meanwhile, answers for itself.
    let socket = unsafe { BorrowedFd::borrow_raw(descriptor) };
    let is = |address: rustix::io::Result<rustix::net::SocketAddrAny>, wanted: SocketAddrV4| {
        address
            .ok()
            .and_then(|address| SocketAddr::try_from(address).ok())
            .is_some_and(|address| address == SocketAddr::V4(wanted))
    };
    is(rustix::net::getsockname(socket), from)
        && is(
            rustix::net::getpeername(socket).and_then(|peer| peer.ok_or(rustix::io::Errno::NOTCONN)),
            to,
        )
}
