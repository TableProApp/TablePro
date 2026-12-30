use tablepro_core::{DriverError, ServerInfo, UnsupportedFeature};

/// The oldest server the driver speaks to. SurrealDB 2.0 settled the
/// record-id and HTTP RPC shapes the driver reads.
const MINIMUM_MAJOR: u32 = 2;

/// The `/version` route answers `surrealdb-2.1.0`. Keep the number, drop
/// the prefix and any pre-release suffix.
pub(crate) fn server_info(raw: &str) -> ServerInfo {
    let version = release(raw).unwrap_or_default();
    let mut parts = version.split(['.', '-']).map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    ServerInfo::new("SurrealDB", raw, major, minor, patch)
}

/// `surrealdb-2.1.0` gives `2.1.0`; a build or pre-release suffix is
/// dropped. `None` when the text names no number.
pub(crate) fn release(raw: &str) -> Option<String> {
    let number: String = raw
        .chars()
        .skip_while(|char| !char.is_ascii_digit())
        .take_while(|char| char.is_ascii_digit() || *char == '.')
        .collect();
    (!number.is_empty()).then_some(number)
}

/// A server older than 2.0 is refused at connect, as the macOS plugin
/// refuses it.
pub(crate) fn check_supported(info: &ServerInfo) -> Result<(), DriverError> {
    if release(&info.version).is_some() && info.major < MINIMUM_MAJOR {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::MinimumVersion {
                required: "SurrealDB 2.0",
            },
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefixed_version_reads_its_number() {
        assert_eq!(
            server_info("surrealdb-2.1.0"),
            ServerInfo::new("SurrealDB", "surrealdb-2.1.0", 2, 1, 0)
        );
        assert_eq!(release("surrealdb-2.1.0-beta.1").as_deref(), Some("2.1.0"));
        assert_eq!(release("unknown"), None);
    }

    #[test]
    fn a_server_before_2_is_refused() {
        assert!(check_supported(&server_info("surrealdb-1.5.0")).is_err());
        assert!(check_supported(&server_info("surrealdb-2.0.0")).is_ok());
        // A server that names no number still connects.
        assert!(check_supported(&server_info("")).is_ok());
    }
}
