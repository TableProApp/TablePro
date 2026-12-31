use crate::{FixtureImage, ServerVersion};

/// The Memcached release a fixture runs. Memcached ships one active line,
/// 1.6, so there is a single release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MemcachedVersion {
    #[default]
    V1_6,
}

impl ServerVersion for MemcachedVersion {
    const VARIABLE: &'static str = "TABLEPRO_TEST_MEMCACHED";
    const ALL: &'static [Self] = &[Self::V1_6];

    fn name(self) -> &'static str {
        match self {
            Self::V1_6 => "1.6",
        }
    }

    fn image(self) -> FixtureImage {
        match self {
            Self::V1_6 => FixtureImage::MEMCACHED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_release_pins_its_image() {
        crate::server_version::tests::check_releases::<MemcachedVersion>("memcached");
        assert_eq!(MemcachedVersion::default().image(), FixtureImage::MEMCACHED);
    }
}
