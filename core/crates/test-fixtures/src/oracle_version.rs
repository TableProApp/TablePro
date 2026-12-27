use crate::{FixtureImage, ServerVersion};

// XE has no Arm image, so 18 and 21 run in CI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OracleVersion {
    V11,
    V18,
    V21,
    #[default]
    V23,
}

impl OracleVersion {
    pub fn major(self) -> u32 {
        match self {
            Self::V11 => 11,
            Self::V18 => 18,
            Self::V21 => 21,
            Self::V23 => 23,
        }
    }

    // 12.1 brought databases inside a database, and the image creates its users in one.
    pub(crate) fn is_container(self) -> bool {
        self.major() >= 12
    }

    pub(crate) fn service(self) -> &'static str {
        match self {
            Self::V11 => "XE",
            Self::V18 | Self::V21 => "XEPDB1",
            Self::V23 => "FREEPDB1",
        }
    }

    pub(crate) fn sid(self) -> &'static str {
        match self {
            Self::V11 | Self::V18 | Self::V21 => "XE",
            Self::V23 => "FREE",
        }
    }
}

impl ServerVersion for OracleVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_ORACLE";
    const ALL: &'static [Self] = &[Self::V11, Self::V18, Self::V21, Self::V23];

    fn name(self) -> &'static str {
        match self {
            Self::V11 => "11",
            Self::V18 => "18",
            Self::V21 => "21",
            Self::V23 => "23",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V11 => FixtureImage::ORACLE_11,
            Self::V18 => FixtureImage::ORACLE_18,
            Self::V21 => FixtureImage::ORACLE_21,
            Self::V23 => FixtureImage::ORACLE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        for &version in OracleVersion::ALL {
            let image = version.image();
            assert_eq!(image.tag, format!("{}-slim-faststart", version.name()));
            assert_eq!(version.name(), version.major().to_string());
            assert_eq!(image.name.ends_with("free"), version == OracleVersion::V23);
        }
    }
}
