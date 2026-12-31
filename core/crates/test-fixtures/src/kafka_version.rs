use crate::{FixtureImage, ServerVersion};

/// The Kafka release a fixture runs: the current major and the last 3.x,
/// both single-node KRaft, no ZooKeeper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KafkaVersion {
    V3_9,
    #[default]
    V4_0,
}

impl KafkaVersion {
    /// The major and minor the image tag starts with.
    pub fn reported(self) -> (u32, u32) {
        match self {
            Self::V3_9 => (3, 9),
            Self::V4_0 => (4, 0),
        }
    }
}

impl ServerVersion for KafkaVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_KAFKA";
    const ALL: &'static [Self] = &[Self::V3_9, Self::V4_0];

    fn name(self) -> &'static str {
        match self {
            Self::V3_9 => "3.9",
            Self::V4_0 => "4.0",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V3_9 => FixtureImage::KAFKA_3_9,
            Self::V4_0 => FixtureImage::KAFKA,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        crate::server_version::tests::check_releases::<KafkaVersion>("apache/kafka");
        for &version in KafkaVersion::ALL {
            let (major, minor) = version.reported();
            assert!(
                version.image().tag.starts_with(&format!("{major}.{minor}")),
                "{version:?} tag {} is not {major}.{minor}.x",
                version.image().tag
            );
            assert_eq!(version.name(), format!("{major}.{minor}"));
        }
        assert_eq!(KafkaVersion::default().image(), FixtureImage::KAFKA);
    }
}
