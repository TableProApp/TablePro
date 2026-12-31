use tablepro_core::ServerInfo;

/// What `/v1/meta` says the cluster is. A key that may not read meta is
/// named without a version.
pub(crate) fn server_info(version: &str) -> ServerInfo {
    let mut parts = version.split(['.', '-']).map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    ServerInfo::new("Weaviate", version, major, minor, patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weaviate_reads_its_version() {
        assert_eq!(server_info("1.24.0"), ServerInfo::new("Weaviate", "1.24.0", 1, 24, 0));
        assert_eq!(
            server_info("1.25.0-rc.1"),
            ServerInfo::new("Weaviate", "1.25.0-rc.1", 1, 25, 0)
        );
        assert_eq!(server_info(""), ServerInfo::new("Weaviate", "", 0, 0, 0));
    }
}
