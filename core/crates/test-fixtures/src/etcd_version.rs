use crate::{FixtureImage, ServerVersion};

/// The etcd release a fixture runs: the current minor and the older one
/// etcd still patches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EtcdVersion {
    V3_5,
    #[default]
    V3_6,
}

impl EtcdVersion {
    /// The major and minor version `maintenance/status` reports.
    pub fn reported(self) -> (u32, u32) {
        match self {
            Self::V3_5 => (3, 5),
            Self::V3_6 => (3, 6),
        }
    }
}

impl ServerVersion for EtcdVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_ETCD";
    const ALL: &'static [Self] = &[Self::V3_5, Self::V3_6];

    fn name(self) -> &'static str {
        match self {
            Self::V3_5 => "3.5",
            Self::V3_6 => "3.6",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V3_5 => FixtureImage::ETCD_3_5,
            Self::V3_6 => FixtureImage::ETCD,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_pins_the_image_of_its_release() {
        crate::server_version::tests::check_releases::<EtcdVersion>("quay.io/coreos/etcd");
        for &version in EtcdVersion::ALL {
            let (major, minor) = version.reported();
            assert_eq!(version.name(), format!("{major}.{minor}"));
            assert!(
                version.image().tag.starts_with(&format!("v{major}.{minor}.")),
                "{version:?} pins {}",
                version.image().tag
            );
        }
        assert_eq!(EtcdVersion::default().image(), FixtureImage::ETCD);
    }
}
