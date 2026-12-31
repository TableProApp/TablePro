use crate::{FixtureImage, ServerVersion};

/// The InfluxDB release a fixture runs: the current 2.x line, and the one
/// before it. Both speak the 1.x-compatible InfluxQL `/query` the driver
/// reads over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InfluxVersion {
    V2_6,
    #[default]
    V2_7,
}

impl InfluxVersion {
    /// The major and minor version `/ping` reports in `x-influxdb-version`.
    pub fn reported(self) -> (u32, u32) {
        match self {
            Self::V2_6 => (2, 6),
            Self::V2_7 => (2, 7),
        }
    }
}

impl ServerVersion for InfluxVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_INFLUXDB";
    const ALL: &'static [Self] = &[Self::V2_6, Self::V2_7];

    fn name(self) -> &'static str {
        match self {
            Self::V2_6 => "2.6",
            Self::V2_7 => "2.7",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V2_6 => FixtureImage::INFLUXDB_2_6,
            Self::V2_7 => FixtureImage::INFLUXDB,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        crate::server_version::tests::check_releases::<InfluxVersion>("influxdb");
        for &version in InfluxVersion::ALL {
            let (major, minor) = version.reported();
            assert_eq!(version.image().tag, format!("{major}.{minor}"));
        }
        assert_eq!(InfluxVersion::default().image(), FixtureImage::INFLUXDB);
    }
}
