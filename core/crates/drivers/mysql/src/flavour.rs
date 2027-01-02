use tablepro_core::ServerInfo;
use tablepro_core::sql_syntax::SqlGrammar;

/// Which server speaking the MySQL protocol is on the other end. They
/// share the wire and most of the SQL, but name their timeouts, error
/// numbers and catalogue columns differently. StarRocks is an OLAP fork
/// that answers the wire with a plain MySQL version, so it is never
/// detected from the banner: its own driver picks it at connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MySqlFlavour {
    MySql,
    MariaDb,
    StarRocks,
}

impl MySqlFlavour {
    /// MariaDB says so in `VERSION()`, as in `11.4.5-MariaDB-ubu2404`.
    /// StarRocks never reaches this: its driver forces the flavour.
    pub fn detect(version: &str) -> Self {
        match version.to_ascii_lowercase().contains("mariadb") {
            true => Self::MariaDb,
            false => Self::MySql,
        }
    }

    pub fn is_starrocks(self) -> bool {
        matches!(self, Self::StarRocks)
    }

    /// StarRocks reads comments its own way, so it has its own grammar; the
    /// others read as MySQL.
    pub fn grammar(self) -> SqlGrammar {
        match self {
            Self::StarRocks => SqlGrammar::StarRocks,
            Self::MySql | Self::MariaDb => SqlGrammar::MySql,
        }
    }

    pub fn product(self) -> &'static str {
        match self {
            Self::MySql => "MySQL",
            Self::MariaDb => "MariaDB",
            Self::StarRocks => "StarRocks",
        }
    }

    /// What the server reported, with its version read from the leading
    /// `major.minor.patch`.
    pub fn server_info(self, version: &str) -> ServerInfo {
        let mut parts = version
            .split(|character: char| !character.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .map(|part| part.parse::<u32>().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        let (major, minor, patch) = (next(), next(), next());
        ServerInfo::new(self.product(), version, major, minor, patch).with_release(release_of(version))
    }
}

/// `VERSION()` may carry a build or packaging suffix after the release, as
/// in `10.11.6-MariaDB-0+deb12u1-log`.
fn release_of(version: &str) -> &str {
    let release = version
        .split(|character: char| !character.is_ascii_digit() && character != '.')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.');
    match release {
        "" => version,
        release => release,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_mariadb_from_version_string() {
        assert_eq!(MySqlFlavour::detect("11.4.5-MariaDB-ubu2404"), MySqlFlavour::MariaDb);
        assert_eq!(MySqlFlavour::detect("10.6.18-mariadb-log"), MySqlFlavour::MariaDb);
        assert_eq!(MySqlFlavour::detect("8.4.3"), MySqlFlavour::MySql);
        assert_eq!(MySqlFlavour::detect("8.0.40-0ubuntu0.24.04.1"), MySqlFlavour::MySql);

        let info = MySqlFlavour::MariaDb.server_info("11.4.5-MariaDB-ubu2404");
        assert_eq!(
            (info.product.as_str(), info.major, info.minor, info.patch),
            ("MariaDB", 11, 4, 5)
        );
        let info = MySqlFlavour::MySql.server_info("8.0.40-0ubuntu0.24.04.1");
        assert_eq!(
            (info.product.as_str(), info.major, info.minor, info.patch),
            ("MySQL", 8, 0, 40)
        );
    }

    #[test]
    fn the_release_leaves_out_the_build_suffix() {
        let info = MySqlFlavour::MariaDb.server_info("10.11.6-MariaDB-0+deb12u1-log");
        assert_eq!(info.release, "10.11.6");
        assert_eq!(info.report(), Some("10.11.6-MariaDB-0+deb12u1-log"));

        let info = MySqlFlavour::MySql.server_info("8.0.40-0ubuntu0.24.04.1");
        assert_eq!(info.release, "8.0.40");

        let info = MySqlFlavour::MySql.server_info("8.4.3");
        assert_eq!(info.release, "8.4.3");
        assert_eq!(info.report(), None);

        assert_eq!(MySqlFlavour::MySql.server_info("").release, "");
    }

    #[test]
    fn starrocks_is_its_own_product_and_never_detected_from_a_banner() {
        assert_eq!(MySqlFlavour::StarRocks.product(), "StarRocks");
        assert!(MySqlFlavour::StarRocks.is_starrocks());
        assert!(!MySqlFlavour::MySql.is_starrocks());
        // A StarRocks frontend answers VERSION() with a plain MySQL number.
        assert_eq!(MySqlFlavour::detect("5.1.0"), MySqlFlavour::MySql);
        assert_eq!(
            MySqlFlavour::StarRocks.server_info("5.1.0").product.as_str(),
            "StarRocks"
        );
    }
}
