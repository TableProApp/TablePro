use std::net::{Ipv4Addr, SocketAddrV4};

// MIB_TCPROW_OWNER_PID: state, local address, local port, remote address, remote port, owning pid.
const ROW_WORDS: usize = 6;

#[cfg(windows)]
const _: () = assert!(
    size_of::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID>() == ROW_WORDS * size_of::<u32>()
);

// MIB_TCPROW_OWNER_MODULE: the words above, then when its socket was bound, as a FILETIME, then the owner's module.
const MODULE_ROW_BYTES: usize = 160;
const BOUND_AT: usize = 24;
// MIB_TCPTABLE_OWNER_MODULE: the entry count, then the rows, aligned for the time each holds.
const MODULE_ROWS_AT: usize = 8;

#[cfg(windows)]
const _: () = {
    use windows_sys::Win32::NetworkManagement::IpHelper::{MIB_TCPROW_OWNER_MODULE, MIB_TCPTABLE_OWNER_MODULE};

    assert!(size_of::<MIB_TCPROW_OWNER_MODULE>() == MODULE_ROW_BYTES);
    assert!(std::mem::offset_of!(MIB_TCPROW_OWNER_MODULE, liCreateTimestamp) == BOUND_AT);
    assert!(std::mem::offset_of!(MIB_TCPTABLE_OWNER_MODULE, table) == MODULE_ROWS_AT);
};

#[cfg(windows)]
const ATTEMPTS: usize = 4;

// The IPv4 connections with their owning pids, as the MIB_TCPTABLE_OWNER_PID words GetExtendedTcpTable fills.
#[cfg(windows)]
pub(super) fn connections() -> std::io::Result<Vec<u32>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::TCP_TABLE_OWNER_PID_CONNECTIONS;

    table(TCP_TABLE_OWNER_PID_CONNECTIONS)
}

// As `connections`, with the time each socket was bound, in MIB_TCPTABLE_OWNER_MODULE's words.
#[cfg(windows)]
pub(super) fn connections_bound() -> std::io::Result<Vec<u64>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::TCP_TABLE_OWNER_MODULE_CONNECTIONS;

    table(TCP_TABLE_OWNER_MODULE_CONNECTIONS)
}

// In words of `W`, which align the buffer as the table's rows need.
#[cfg(windows)]
fn table<W: Copy + Default>(
    class: windows_sys::Win32::NetworkManagement::IpHelper::TCP_TABLE_CLASS,
) -> std::io::Result<Vec<W>> {
    use std::io;

    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, FALSE, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::GetExtendedTcpTable;
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    let mut bytes: u32 = 0;
    // The first call sizes the table, which can grow before the next one fills it.
    for _ in 0..ATTEMPTS {
        let words = usize::try_from(bytes)
            .map_err(io::Error::other)?
            .div_ceil(size_of::<W>());
        let mut table = vec![W::default(); words];
        let buffer: *mut core::ffi::c_void = if table.is_empty() {
            std::ptr::null_mut()
        } else {
            table.as_mut_ptr().cast()
        };
        // SAFETY: `buffer` is null while `bytes` is 0, else `table`: aligned for the rows, `bytes` long or more.
        let status = unsafe { GetExtendedTcpTable(buffer, &mut bytes, FALSE, u32::from(AF_INET), class, 0) };
        match status {
            NO_ERROR => return Ok(table),
            ERROR_INSUFFICIENT_BUFFER => {}
            error => return Err(io::Error::from_raw_os_error(error.cast_signed())),
        }
    }
    Err(io::Error::other("the TCP table kept growing while it was read"))
}

// Each row is from its socket's side, so the peer's has the peer as its local end and `local` as its remote.
pub(super) fn owner(table: &[u32], peer: SocketAddrV4, local: SocketAddrV4) -> Option<u32> {
    let (&count, rows) = table.split_first()?;
    let count = usize::try_from(count).ok()?;
    let (rows, _) = rows.as_chunks::<ROW_WORDS>();
    rows.iter()
        .take(count)
        .find_map(|&[_state, from, from_port, to, to_port, pid]| {
            (endpoint(from, from_port) == peer && endpoint(to, to_port) == local).then_some(pid)
        })
}

// The owner and when its socket was bound, a FILETIME of 0 where the table gives none.
pub(super) fn owner_bound(table: &[u64], peer: SocketAddrV4, local: SocketAddrV4) -> Option<(u32, i64)> {
    let bytes: Vec<u8> = table.iter().flat_map(|word| word.to_ne_bytes()).collect();
    let count = usize::try_from(u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let word = |row: &[u8], at: usize| {
        row.get(at..at + 4)
            .and_then(|word| word.try_into().ok())
            .map(u32::from_ne_bytes)
    };
    bytes
        .get(MODULE_ROWS_AT..)?
        .as_chunks::<MODULE_ROW_BYTES>()
        .0
        .iter()
        .take(count)
        .find_map(|row| {
            let [from, from_port, to, to_port, pid] = [4, 8, 12, 16, 20].map(|at| word(row, at).unwrap_or_default());
            let bound = i64::from_ne_bytes(row.get(BOUND_AT..BOUND_AT + 8)?.try_into().ok()?);
            (endpoint(from, from_port) == peer && endpoint(to, to_port) == local).then_some((pid, bound))
        })
}

// Both in network byte order; only the port's low 16 bits are set, the rest may be garbage.
fn endpoint(address: u32, port: u32) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::from(address.to_ne_bytes()), u16::from_be(port as u16))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(from: u16, to: u16, pid: u32) -> [u32; ROW_WORDS] {
        let loopback = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
        let port = |port: u16| u32::from(port.to_be()) | 0xBEEF_0000;
        [5, loopback, port(from), loopback, port(to), pid]
    }

    fn loopback(port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
    }

    #[test]
    fn the_peers_row_names_its_process() {
        let mut table = vec![3];
        table.extend(row(8080, 50_000, 7));
        table.extend(row(50_000, 8080, 4242));
        table.extend(row(50_002, 8080, 9));
        table.extend(row(50_003, 8080, 11));

        assert_eq!(owner(&table, loopback(50_000), loopback(8080)), Some(4242));
        assert_eq!(owner(&table, loopback(50_001), loopback(8080)), None);
        assert_eq!(
            owner(&table, loopback(50_003), loopback(8080)),
            None,
            "a row past the entry count is not read"
        );
        assert_eq!(owner(&[], loopback(50_000), loopback(8080)), None);
    }

    fn module_row(from: u16, to: u16, pid: u32, bound: i64) -> Vec<u8> {
        let mut row: Vec<u8> = row(from, to, pid).iter().flat_map(|word| word.to_ne_bytes()).collect();
        row.extend(bound.to_ne_bytes());
        row.resize(MODULE_ROW_BYTES, 0xAB);
        row
    }

    fn words(bytes: &[u8]) -> Vec<u64> {
        bytes
            .chunks(8)
            .map(|chunk| {
                let mut word = [0_u8; 8];
                word[..chunk.len()].copy_from_slice(chunk);
                u64::from_ne_bytes(word)
            })
            .collect()
    }

    #[test]
    fn the_peers_module_row_names_its_process_and_when_its_socket_was_bound() {
        let mut table = 2_u32.to_ne_bytes().to_vec();
        table.resize(MODULE_ROWS_AT, 0);
        table.extend(module_row(8080, 50_000, 7, 1));
        table.extend(module_row(50_000, 8080, 4242, 133_900_000_000_000_000));
        table.extend(module_row(50_003, 8080, 11, 3));

        let table = words(&table);

        assert_eq!(
            owner_bound(&table, loopback(50_000), loopback(8080)),
            Some((4242, 133_900_000_000_000_000))
        );
        assert_eq!(owner_bound(&table, loopback(50_001), loopback(8080)), None);
        assert_eq!(
            owner_bound(&table, loopback(50_003), loopback(8080)),
            None,
            "a row past the entry count is not read"
        );
        assert_eq!(owner_bound(&[], loopback(50_000), loopback(8080)), None);
    }
}
