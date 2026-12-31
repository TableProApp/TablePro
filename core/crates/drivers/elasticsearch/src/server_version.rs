use tablepro_core::ServerInfo;

use crate::wire::RootInfo;

/// What the cluster is, from `GET /`. OpenSearch forked the REST API and
/// names itself in `version.distribution`, so it is told apart and shown
/// under its own name.
pub(crate) fn server_info(root: &RootInfo) -> ServerInfo {
    let product = match root.version.distribution.as_deref() {
        Some(name) if name.eq_ignore_ascii_case("opensearch") => "OpenSearch",
        _ => "Elasticsearch",
    };
    let (major, minor, patch) = parse(&root.version.number);
    ServerInfo::new(product, root.version.number.clone(), major, minor, patch)
}

/// The three parts of a `major.minor.patch` release. A suffix such as
/// `-SNAPSHOT` is ignored.
fn parse(number: &str) -> (u32, u32, u32) {
    let core = number.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use crate::wire::VersionInfo;

    use super::*;

    fn root(number: &str, distribution: Option<&str>) -> RootInfo {
        RootInfo {
            version: VersionInfo {
                number: number.to_owned(),
                distribution: distribution.map(str::to_owned),
            },
            tagline: String::new(),
        }
    }

    #[test]
    fn a_release_splits_into_three_numbers() {
        assert_eq!(parse("8.13.4"), (8, 13, 4));
        assert_eq!(parse("7.17.0-SNAPSHOT"), (7, 17, 0));
        assert_eq!(parse(""), (0, 0, 0));
    }

    #[test]
    fn opensearch_shows_under_its_own_name() {
        let info = server_info(&root("2.13.0", Some("opensearch")));

        assert_eq!(info.product, "OpenSearch");
        assert_eq!((info.major, info.minor, info.patch), (2, 13, 0));
    }

    #[test]
    fn a_node_without_a_distribution_is_elasticsearch() {
        assert_eq!(server_info(&root("8.13.4", None)).product, "Elasticsearch");
    }
}
