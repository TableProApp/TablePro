//! Which server is on the other end. CockroachDB speaks PostgreSQL's
//! protocol and has its catalog, but keeps no transaction ids, runs
//! schema changes as jobs outside the transaction, and takes only part of
//! the DDL. KingbaseES speaks the same protocol and reads the same
//! catalog; it is PostgreSQL-compatible here, carrying its own name and
//! build string.

use tablepro_core::ServerInfo;
use tablepro_core::sql_syntax::SqlGrammar;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ServerProduct {
    PostgreSql,
    CockroachDb,
    KingbaseEs,
}

const COCKROACH_NAME: &str = "CockroachDB";
const KINGBASE_NAME: &str = "KingbaseES";

impl ServerProduct {
    /// From `version()`, the one report that names the product:
    /// `server_version` is the PostgreSQL release the server imitates.
    pub(crate) fn of_report(report: &str) -> Self {
        let report = report.trim_start();
        if report.starts_with(COCKROACH_NAME) {
            Self::CockroachDb
        } else if report.starts_with(KINGBASE_NAME) {
            Self::KingbaseEs
        } else {
            Self::PostgreSql
        }
    }

    pub(crate) fn of(server: &ServerInfo) -> Self {
        Self::of_report(&server.product)
    }

    pub(crate) fn grammar(self) -> SqlGrammar {
        match self {
            Self::PostgreSql => SqlGrammar::PostgreSql,
            Self::CockroachDb => SqlGrammar::CockroachDb,
            Self::KingbaseEs => SqlGrammar::KingbaseEs,
        }
    }

    pub(crate) fn is_cockroach(self) -> bool {
        self == Self::CockroachDb
    }
}

/// `CockroachDB CCL v26.4.3 (aarch64-unknown-linux-gnu, built ...)`. The
/// version numbers are CockroachDB's own.
pub(crate) fn cockroach_info(report: &str) -> ServerInfo {
    let release = report
        .split_whitespace()
        .filter_map(|word| word.strip_prefix('v'))
        .find(|release| release.starts_with(|first: char| first.is_ascii_digit()))
        .unwrap_or_default();
    let mut numbers = release
        .split(|c: char| !c.is_ascii_digit())
        .map(|number| number.parse::<u32>().unwrap_or_default());
    let mut next = || numbers.next().unwrap_or_default();
    let (major, minor, patch) = (next(), next(), next());
    ServerInfo::new(COCKROACH_NAME, report, major, minor, patch).with_release(release)
}

/// `KingbaseES V008R006C008B0014 on x86_64-pc-linux-gnu, compiled by gcc ...`.
/// KingbaseES reports the PostgreSQL release it is built on in
/// `server_version`, and its own build string in `version()`. The major
/// and minor passed in are that PostgreSQL release, which every catalog
/// read and version gate is written against; the build string is the
/// release a person sees.
pub(crate) fn kingbase_info(report: &str, major: u32, minor: u32) -> ServerInfo {
    let is_build = |word: &&str| {
        word.starts_with(|first: char| first.is_ascii_alphabetic()) && word.contains(|c: char| c.is_ascii_digit())
    };
    let build = report.split_whitespace().nth(1).filter(is_build).unwrap_or_default();
    ServerInfo::new(KINGBASE_NAME, report, major, minor, 0).with_release(build)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_product_is_read_from_the_version_report() {
        assert_eq!(
            ServerProduct::of_report("CockroachDB CCL v26.4.3 (aarch64-unknown-linux-gnu, built 2026/12/09)"),
            ServerProduct::CockroachDb
        );
        assert_eq!(
            ServerProduct::of_report("KingbaseES V008R006C008B0014 on x86_64-pc-linux-gnu, compiled by gcc"),
            ServerProduct::KingbaseEs
        );
        assert_eq!(
            ServerProduct::of_report("PostgreSQL 18.1 on aarch64-unknown-linux-musl, compiled by gcc"),
            ServerProduct::PostgreSql
        );
        assert_eq!(ServerProduct::of_report(""), ServerProduct::PostgreSql);
    }

    #[test]
    fn kingbasees_keeps_its_own_name_and_build_over_the_postgresql_release() {
        let report = "KingbaseES V008R006C008B0014 on x86_64-pc-linux-gnu, compiled by gcc (GCC) 4.8.5, 64-bit";
        let server = kingbase_info(report, 12, 1);

        assert_eq!(server.product, "KingbaseES");
        assert_eq!((server.major, server.minor), (12, 1));
        assert_eq!(server.release, "V008R006C008B0014");
        assert_eq!(server.report(), Some(report));
        assert_eq!(ServerProduct::of(&server), ServerProduct::KingbaseEs);
    }

    #[test]
    fn cockroachdb_is_named_with_its_own_version() {
        let report = "CockroachDB CCL v26.4.3 (aarch64-unknown-linux-gnu, built 2026/12/09 12:22:29, go1.26.11)";
        let server = cockroach_info(report);

        assert_eq!(server.product, "CockroachDB");
        assert_eq!((server.major, server.minor, server.patch), (26, 4, 3));
        assert_eq!(server.release, "26.4.3");
        assert_eq!(server.report(), Some(report));
        assert_eq!(ServerProduct::of(&server), ServerProduct::CockroachDb);
    }

    #[test]
    fn a_pre_release_keeps_its_suffix() {
        let server = cockroach_info("CockroachDB CCL v27.1.0-alpha.2 (x86_64-pc-linux-gnu)");

        assert_eq!(server.release, "27.1.0-alpha.2");
        assert_eq!((server.major, server.minor, server.patch), (27, 1, 0));
    }
}
