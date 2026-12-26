use std::ffi::c_int;
use std::io;
use std::mem::size_of;
use std::net::{Ipv4Addr, SocketAddrV4};

use rustix::process::{Resource, getrlimit};

// kern.maxfilesperproc never goes past it on iOS, and a Mac app that raised its limit further holds nothing up there.
const MOST_DESCRIPTORS: u64 = 1 << 20;

type AddressOf = unsafe extern "C" fn(c_int, *mut libc::sockaddr, *mut libc::socklen_t) -> c_int;

// Apple's sandbox shows a process no socket table, only its own sockets.
pub(super) fn holds(peer: SocketAddrV4, local: SocketAddrV4) -> io::Result<bool> {
    let limit = getrlimit(Resource::Nofile).current.unwrap_or(MOST_DESCRIPTORS);
    let last = i32::try_from(limit.min(MOST_DESCRIPTORS)).map_err(io::Error::other)?;
    Ok((0..last).any(|descriptor| {
        address(libc::getsockname, descriptor) == Some(peer)
            && address(libc::getpeername, descriptor) == Some(local)
            && is_stream(descriptor)
    }))
}

// Asked by number, not through a duplicate: closing one would drop SQLite's locks on the file it stands for.
fn address(ask: AddressOf, descriptor: c_int) -> Option<SocketAddrV4> {
    let mut address = libc::sockaddr_in {
        sin_len: 0,
        sin_family: 0,
        sin_port: 0,
        sin_addr: libc::in_addr { s_addr: 0 },
        sin_zero: [0; 8],
    };
    let size = libc::socklen_t::try_from(size_of::<libc::sockaddr_in>()).ok()?;
    let mut length = size;
    // SAFETY: a closed number gets an error, and the kernel writes at most `length` bytes, the size of `address`.
    let answer = unsafe { ask(descriptor, (&raw mut address).cast(), &raw mut length) };
    let is_ipv4 = answer == 0 && length == size && c_int::from(address.sin_family) == libc::AF_INET;
    is_ipv4.then(|| {
        SocketAddrV4::new(
            Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)),
            u16::from_be(address.sin_port),
        )
    })
}

fn is_stream(descriptor: c_int) -> bool {
    let mut kind: c_int = 0;
    let Ok(mut length) = libc::socklen_t::try_from(size_of::<c_int>()) else {
        return false;
    };
    // SAFETY: as above, with `kind` for the answer.
    let answer = unsafe {
        libc::getsockopt(
            descriptor,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut kind).cast(),
            &raw mut length,
        )
    };
    answer == 0 && kind == libc::SOCK_STREAM
}
