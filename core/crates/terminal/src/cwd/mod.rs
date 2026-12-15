use std::path::PathBuf;

// The folder a new shell may start in, from what a program reported as its working directory: an OSC 7 file URL whose
// host is this machine, naming a folder that exists now. A bare path (OSC 9;9, OSC 1337 CurrentDir) names no host, so
// a program on another machine could have sent it, and it is refused (core ADR 0139).
pub fn local_directory(uri: &str) -> Option<PathBuf> {
    let path = local_path(uri, host_name().as_deref())?;
    // A trailing dot needs permission to enter the folder, which a shell starting there needs too.
    path.join(".").is_dir().then_some(path)
}

pub(crate) fn local_path(uri: &str, this_host: Option<&str>) -> Option<PathBuf> {
    let rest = strip_prefix_ignoring_case(uri, "file://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let slash = rest.find('/')?;
    let (host, encoded) = rest.split_at(slash);
    if !is_this_host(host, this_host) {
        return None;
    }
    let bytes = percent_decode(encoded)?;
    if bytes.contains(&0) {
        return None;
    }
    let path = to_path(bytes)?;
    path.is_absolute().then_some(path)
}

fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

fn is_this_host(host: &str, this_host: Option<&str>) -> bool {
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let Some(this_host) = this_host.filter(|name| !name.is_empty()) else {
        return false;
    };
    if host.eq_ignore_ascii_case(this_host) {
        return true;
    }
    // A shell may send the short name where the system reports a dotted one, or the reverse. Two dotted names are
    // compared whole, so another machine with the same short name in a different domain is not this one.
    let short = |name: &str| name.split('.').next().unwrap_or_default().to_owned();
    (!host.contains('.') || !this_host.contains('.')) && short(host).eq_ignore_ascii_case(&short(this_host))
}

fn percent_decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut input = text.bytes();
    while let Some(byte) = input.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let high = hex(input.next()?)?;
        let low = hex(input.next()?)?;
        bytes.push(high << 4 | low);
    }
    Some(bytes)
}

fn hex(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}

#[cfg(unix)]
fn to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

// A Windows file URL writes the drive after the host's slash: file:///C:/Users. Without one the path could name a
// share, and the check that the folder exists would sign in to another machine.
#[cfg(not(unix))]
fn to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    let text = String::from_utf8(bytes).ok()?;
    match text.as_bytes() {
        [b'/', letter, b':', ..] if letter.is_ascii_alphabetic() => Some(PathBuf::from(&text[1..])),
        _ => None,
    }
}

#[cfg(unix)]
fn host_name() -> Option<String> {
    let name = rustix::system::uname();
    Some(name.nodename().to_string_lossy().into_owned())
}

#[cfg(windows)]
fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

#[cfg(not(any(unix, windows)))]
fn host_name() -> Option<String> {
    None
}

#[cfg(test)]
mod tests;
