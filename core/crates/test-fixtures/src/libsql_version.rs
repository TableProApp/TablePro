use crate::{FixtureImage, ServerVersion};

/// The libSQL server release a fixture runs: the last one the project
/// published.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LibsqlVersion {
    #[default]
    V0_24,
}

impl LibsqlVersion {
    /// The version of SQLite `sqlite_version()` reports.
    pub fn sqlite(self) -> (u32, u32) {
        match self {
            Self::V0_24 => (3, 45),
        }
    }
}

impl ServerVersion for LibsqlVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_LIBSQL";
    const ALL: &'static [Self] = &[Self::V0_24];

    fn name(self) -> &'static str {
        match self {
            Self::V0_24 => "0.24",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V0_24 => FixtureImage::LIBSQL,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        crate::server_version::tests::check_releases::<LibsqlVersion>("ghcr.io/tursodatabase/libsql-server");
        for &version in LibsqlVersion::ALL {
            assert!(
                version.image().tag.starts_with(&format!("v{}.", version.name())),
                "{version:?}"
            );
        }
        assert_eq!(LibsqlVersion::default().image(), FixtureImage::LIBSQL);
    }
}
