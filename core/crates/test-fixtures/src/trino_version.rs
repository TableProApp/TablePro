use crate::{FixtureImage, ServerVersion};

/// The Trino release a fixture runs. Trino ships a new numbered release
/// most months with no long-term line, so the fixture pins one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrinoVersion {
    #[default]
    V476,
}

impl TrinoVersion {
    /// The major version `SELECT version()` reports.
    pub fn reported(self) -> u32 {
        match self {
            Self::V476 => 476,
        }
    }
}

impl ServerVersion for TrinoVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_TRINO";
    const ALL: &'static [Self] = &[Self::V476];

    fn name(self) -> &'static str {
        match self {
            Self::V476 => "476",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V476 => FixtureImage::TRINO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        crate::server_version::tests::check_releases::<TrinoVersion>("trinodb/trino");
        for &version in TrinoVersion::ALL {
            assert_eq!(version.image().tag, version.reported().to_string());
            assert_eq!(version.name(), version.image().tag);
        }
        assert_eq!(TrinoVersion::default().image(), FixtureImage::TRINO);
    }
}
