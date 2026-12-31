use tablepro_core::ServerInfo;

/// Neo4j reports itself through `CALL dbms.components()`: a name
/// (`Neo4j Kernel`), a one-element version list such as `5.26.0`, and an
/// edition (`community` or `enterprise`). This turns the version string
/// and edition into a `ServerInfo`.
pub(crate) fn server_info(versions: &[String], edition: &str) -> ServerInfo {
    let version = versions.first().map(String::as_str).unwrap_or_default();
    let product = match edition.trim().to_ascii_lowercase().as_str() {
        "enterprise" => "Neo4j Enterprise",
        _ => "Neo4j",
    };
    let mut parts = version.split(['.', '-']).map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    ServerInfo::new(product, version, major, minor, patch)
}

// A login that may not run the procedure connects without a version.
pub(crate) fn unknown() -> ServerInfo {
    ServerInfo::new("Neo4j", "", 0, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn community_reads_its_version() {
        let info = server_info(&["5.26.0".to_owned()], "community");

        assert_eq!(info, ServerInfo::new("Neo4j", "5.26.0", 5, 26, 0));
    }

    #[test]
    fn enterprise_is_named_apart() {
        let info = server_info(&["5.26.1".to_owned()], "enterprise");

        assert_eq!(info, ServerInfo::new("Neo4j Enterprise", "5.26.1", 5, 26, 1));
    }

    #[test]
    fn a_calendar_version_reads_its_first_three_parts() {
        let info = server_info(&["2025.01.0".to_owned()], "community");

        assert_eq!(info, ServerInfo::new("Neo4j", "2025.01.0", 2025, 1, 0));
    }

    #[test]
    fn no_version_is_the_unknown_server() {
        assert_eq!(server_info(&[], ""), ServerInfo::new("Neo4j", "", 0, 0, 0));
        assert_eq!(unknown(), ServerInfo::new("Neo4j", "", 0, 0, 0));
    }
}
