use tablepro_core::ServerInfo;

/// What the `VERSION` line reports. A login that may not ask connects
/// without a version.
pub(crate) fn server_info(line: &str) -> ServerInfo {
    let version = line.trim().strip_prefix("VERSION ").unwrap_or("").trim();
    let mut parts = version.split('.').map(|part| {
        part.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    let mut next = || parts.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    ServerInfo::new("Memcached", version, major, minor, patch)
}

pub(crate) fn unknown() -> ServerInfo {
    ServerInfo::new("Memcached", "", 0, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_line_reads_its_numbers() {
        assert_eq!(
            server_info("VERSION 1.6.45"),
            ServerInfo::new("Memcached", "1.6.45", 1, 6, 45)
        );
    }

    #[test]
    fn a_build_suffix_is_ignored() {
        assert_eq!(
            server_info("VERSION 1.6.9_42_gf8a1c3b"),
            ServerInfo::new("Memcached", "1.6.9_42_gf8a1c3b", 1, 6, 9)
        );
    }

    #[test]
    fn a_line_without_a_version_is_still_memcached() {
        assert_eq!(server_info("VERSION "), ServerInfo::new("Memcached", "", 0, 0, 0));
        assert_eq!(unknown(), ServerInfo::new("Memcached", "", 0, 0, 0));
    }
}
