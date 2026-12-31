use crate::{FixtureImage, ServerVersion};

/// The Qdrant release a fixture runs: the newest, and one older line still
/// in support.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum QdrantVersion {
    V1_11,
    #[default]
    V1_12,
}

impl ServerVersion for QdrantVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_QDRANT";
    const ALL: &'static [Self] = &[Self::V1_11, Self::V1_12];

    fn name(self) -> &'static str {
        match self {
            Self::V1_11 => "1.11",
            Self::V1_12 => "1.12",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V1_11 => FixtureImage::QDRANT_1_11,
            Self::V1_12 => FixtureImage::QDRANT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_qdrant_image() {
        crate::server_version::tests::check_releases::<QdrantVersion>("qdrant/qdrant");
        assert_eq!(QdrantVersion::default().image(), FixtureImage::QDRANT);
    }
}
