use crate::{FixtureImage, ServerVersion};

/// The SurrealDB release a fixture runs: the newest 2.x, and the 2.0 floor
/// the driver still speaks to (`server_version::MINIMUM_MAJOR`). 3.x and
/// 4.x exist but the driver's HTTP RPC is proven against 2.x only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SurrealVersion {
    V2_0,
    #[default]
    V2_7,
}

impl SurrealVersion {
    /// The major and minor version the `version` RPC reports.
    pub fn reported(self) -> (u32, u32) {
        match self {
            Self::V2_0 => (2, 0),
            Self::V2_7 => (2, 7),
        }
    }
}

impl ServerVersion for SurrealVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_SURREALDB";
    const ALL: &'static [Self] = &[Self::V2_0, Self::V2_7];

    fn name(self) -> &'static str {
        match self {
            Self::V2_0 => "2.0",
            Self::V2_7 => "2.7",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V2_0 => FixtureImage::SURREALDB_2_0,
            Self::V2_7 => FixtureImage::SURREALDB,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        crate::server_version::tests::check_releases::<SurrealVersion>("surrealdb/surrealdb");
        for &version in SurrealVersion::ALL {
            let (major, minor) = version.reported();
            assert!(
                version.image().tag.starts_with(&format!("v{major}.{minor}.")),
                "{version:?}"
            );
        }
        assert_eq!(SurrealVersion::default().image(), FixtureImage::SURREALDB);
    }
}
