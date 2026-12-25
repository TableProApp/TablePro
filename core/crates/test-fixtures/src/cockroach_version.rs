use crate::{FixtureImage, ServerVersion};

/// The CockroachDB release line a fixture runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CockroachVersion {
    V25_4,
    #[default]
    V26_4,
}

impl CockroachVersion {
    pub fn reported(self) -> (u32, u32) {
        match self {
            Self::V25_4 => (25, 4),
            Self::V26_4 => (26, 4),
        }
    }
}

impl ServerVersion for CockroachVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_COCKROACH";
    const ALL: &'static [Self] = &[Self::V25_4, Self::V26_4];

    fn name(self) -> &'static str {
        match self {
            Self::V25_4 => "25.4",
            Self::V26_4 => "26.4",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V25_4 => FixtureImage::COCKROACH_25_4,
            Self::V26_4 => FixtureImage::COCKROACH,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_line() {
        crate::server_version::tests::check_releases::<CockroachVersion>("cockroachdb/cockroach");
        for &version in CockroachVersion::ALL {
            let (major, minor) = version.reported();
            assert_eq!(version.name(), format!("{major}.{minor}"));
            assert_eq!(version.image().tag, format!("latest-v{major}.{minor}"));
        }
        assert_eq!(CockroachVersion::default().image(), FixtureImage::COCKROACH);
    }
}
