/// What the server said it is.
///
/// The product name is separate from the version string because
/// MariaDB reports itself through MySQL's own version field, and the
/// two need different SQL for the same question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub product: String,
    /// As the server reported it, with any build or packaging text.
    pub version: String,
    pub major: u32,
    pub minor: u32,
    /// The third number, which MySQL ships features in (8.0.13, 8.0.21).
    /// Zero for an engine whose version has no third number.
    pub patch: u32,
    /// The release alone, as a person names it: `16.4` of
    /// `16.4 (Debian 16.4-1.pgdg120+1)`. Empty when the server did not say.
    pub release: String,
    /// The engine is a library in this process, as SQLite is, so the
    /// version is the library's and there is no server.
    pub in_process: bool,
}

impl ServerInfo {
    pub fn new(product: impl Into<String>, version: impl Into<String>, major: u32, minor: u32, patch: u32) -> Self {
        let version = version.into();
        Self {
            product: product.into(),
            release: version.clone(),
            version,
            major,
            minor,
            patch,
            in_process: false,
        }
    }

    /// An engine linked into this process, whose version is the library's.
    pub fn library(product: impl Into<String>, version: impl Into<String>, major: u32, minor: u32, patch: u32) -> Self {
        Self {
            in_process: true,
            ..Self::new(product, version, major, minor, patch)
        }
    }

    /// For an engine whose report says more than its release.
    #[must_use]
    pub fn with_release(self, release: impl Into<String>) -> Self {
        Self {
            release: release.into(),
            ..self
        }
    }

    /// The full report, when it says more than the release. A leading
    /// `v`, as DuckDB's `v1.5.6`, says nothing more.
    pub fn report(&self) -> Option<&str> {
        let reported = self.version.trim();
        let more = !reported.is_empty()
            && reported != self.release
            && reported.strip_prefix(['v', 'V']) != Some(self.release.as_str());
        more.then_some(self.version.as_str())
    }

    /// Whether the server is at least this version, for a feature that
    /// arrived in one.
    pub fn at_least(&self, major: u32, minor: u32, patch: u32) -> bool {
        (self.major, self.minor, self.patch) >= (major, minor, patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_gate_compares_minor_versions_too() {
        let server = ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0);

        assert!(server.at_least(13, 0, 0));
        assert!(server.at_least(16, 2, 0));
        assert!(!server.at_least(16, 3, 0));
        assert!(!server.at_least(17, 0, 0));
    }

    #[test]
    fn a_version_gate_compares_patch_versions_too() {
        let server = ServerInfo::new("MySQL", "8.0.20", 8, 0, 20);

        assert!(server.at_least(8, 0, 13));
        assert!(!server.at_least(8, 0, 21));
        assert!(server.at_least(5, 7, 44), "a newer minor outranks any patch");
    }

    #[test]
    fn a_report_that_is_its_release_adds_nothing() {
        let server = ServerInfo::new("Redis", "7.4.1", 7, 4, 1);

        assert_eq!(server.release, "7.4.1");
        assert_eq!(server.report(), None);
        assert!(!server.in_process);
    }

    #[test]
    fn a_report_with_more_than_the_release_is_kept_beside_it() {
        let server = ServerInfo::new("PostgreSQL", "16.4 (Debian 16.4-1.pgdg120+1)", 16, 4, 0).with_release("16.4");

        assert_eq!(server.release, "16.4");
        assert_eq!(server.report(), Some("16.4 (Debian 16.4-1.pgdg120+1)"));
    }

    #[test]
    fn a_leading_v_is_no_more_than_the_release() {
        let library = ServerInfo::library("DuckDB", "v1.5.6", 1, 5, 6).with_release("1.5.6");

        assert_eq!(library.report(), None);
    }

    #[test]
    fn a_server_that_did_not_say_has_no_release_or_report() {
        let server = ServerInfo::new("MongoDB", "", 0, 0, 0);

        assert_eq!(server.release, "");
        assert_eq!(server.report(), None);
    }

    #[test]
    fn a_library_runs_in_this_process() {
        let library = ServerInfo::library("SQLite", "3.53.4", 3, 53, 4);

        assert!(library.in_process);
        assert_eq!(library.release, "3.53.4");
        assert!(library.at_least(3, 53, 4));
    }
}
