// Which process holds a socket, from the file descriptors and parents proc(5) lists for this user's processes.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::Path;

// A client and what it starts are a handful of processes; a tree past this is not searched further.
const TREE_LIMIT: usize = 256;

// `pid` or a process it started holds the socket with this inode. A process that ended holds nothing.
pub(super) fn holds_socket(pid: u32, inode: u64) -> io::Result<bool> {
    let wanted = format!("socket:[{inode}]");
    let mut children: Option<HashMap<u32, Vec<u32>>> = None;
    let mut queue = VecDeque::from([pid]);
    let mut searched = 0;
    while let Some(next) = queue.pop_front() {
        if holds(next, &wanted) {
            return Ok(true);
        }
        searched += 1;
        if searched == TREE_LIMIT {
            break;
        }
        // The whole table is read only when the process itself does not hold it.
        let children = match &mut children {
            Some(children) => children,
            None => children.insert(read_children()?),
        };
        queue.extend(children.get(&next).into_iter().flatten());
    }
    Ok(false)
}

fn holds(pid: u32, wanted: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(Path::new("/proc").join(pid.to_string()).join("fd")) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| std::fs::read_link(entry.path()).is_ok_and(|target| target.as_os_str() == wanted))
}

fn read_children() -> io::Result<HashMap<u32, Vec<u32>>> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for entry in std::fs::read_dir("/proc")?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        // A process that ends while the table is read is simply not in it.
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(parent) = parent_of(&stat) {
            children.entry(parent).or_default().push(pid);
        }
    }
    Ok(children)
}

// `pid (comm) state ppid ...`: the name can hold spaces and parentheses, so the fields start after the last `)`.
fn parent_of(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_ascii_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::process::{Command, Stdio};

    use super::*;

    fn inode_of(stream: &TcpStream) -> u64 {
        std::fs::metadata(format!("/proc/self/fd/{}", stream.as_raw_fd()))
            .unwrap()
            .ino()
    }

    // A process of this user that is not this one; what it runs does not matter.
    #[expect(clippy::disallowed_methods, reason = "a test child that runs nothing of the user's")]
    fn sleeper() -> std::process::Child {
        Command::new("sleep").arg("30").stdin(Stdio::null()).spawn().unwrap()
    }

    #[test]
    fn the_parent_is_the_field_after_the_state() {
        assert_eq!(parent_of("4242 (psql) S 4200 4242 4200 34816"), Some(4200));
        assert_eq!(parent_of("4242 (my (odd) name) R 1 4242"), Some(1));
        assert_eq!(parent_of("4242 (psql"), None);
    }

    #[test]
    fn a_socket_this_process_holds_is_its_own_and_not_its_childs() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let inode = inode_of(&client);
        let mut child = sleeper();

        let ours = holds_socket(std::process::id(), inode).unwrap();
        let childs = holds_socket(child.id(), inode).unwrap();

        let _ = child.kill();
        let _ = child.wait();
        assert!(ours);
        assert!(!childs, "the standard library opens sockets close-on-exec");
    }

    #[test]
    fn a_socket_a_child_holds_counts_for_its_parent() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let inode = inode_of(&client);
        rustix::io::fcntl_setfd(&client, rustix::io::FdFlags::empty()).unwrap();
        let mut child = sleeper();
        drop(client);

        let parents = holds_socket(std::process::id(), inode).unwrap();
        let childs = holds_socket(child.id(), inode).unwrap();

        let _ = child.kill();
        let _ = child.wait();
        assert!(parents, "the child it started holds it");
        assert!(childs);
    }

    #[test]
    fn a_process_that_is_gone_holds_nothing() {
        assert!(!holds_socket(u32::MAX, 1).unwrap());
    }
}
