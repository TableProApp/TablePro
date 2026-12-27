use std::path::PathBuf;

use tablepro_core::{
    CertificateFileProblem, ConfigError, ConnectionWarning, TlsCapabilities, TlsConfig, TlsMode, TransportClass,
};

// What a saved mode means here. The protocol has no TLS that is used only when offered, so Prefer goes without and
// says so. Neither it nor Verify CA is in the list the forms show.
pub(crate) fn settle(
    asked: &TlsConfig,
    capabilities: &TlsCapabilities,
    route: TransportClass,
) -> Result<(TlsConfig, Option<ConnectionWarning>), ConfigError> {
    let as_mode = |mode| TlsConfig { mode, ..asked.clone() };
    match asked.mode {
        TlsMode::Prefer => {
            let plain = as_mode(TlsMode::Disable);
            plain.validate(capabilities, route)?;
            Ok((plain, Some(ConnectionWarning::TlsNotUsed)))
        }
        TlsMode::VerifyCa => {
            as_mode(TlsMode::VerifyFull).validate(capabilities, route)?;
            if asked.ca_file.is_none() {
                return Err(ConfigError::CaFile {
                    path: PathBuf::new(),
                    problem: CertificateFileProblem::NoCertificates,
                });
            }
            Ok((asked.clone(), None))
        }
        _ => {
            asked.validate(capabilities, route)?;
            Ok((asked.clone(), None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::CAPABILITIES;

    fn settled(mode: TlsMode, ca_file: Option<&str>) -> Result<(TlsConfig, Option<ConnectionWarning>), ConfigError> {
        let root = if cfg!(windows) { "C:/" } else { "/" };
        let asked = TlsConfig {
            mode,
            ca_file: ca_file.map(|name| PathBuf::from(format!("{root}{name}"))),
            ..TlsConfig::disabled()
        };
        let capabilities = CAPABILITIES.tls.as_ref().expect("Oracle speaks TLS");
        settle(&asked, capabilities, TransportClass::DirectTcp)
    }

    #[test]
    fn prefer_goes_without_tls_and_says_so() {
        assert_eq!(
            settled(TlsMode::Prefer, None),
            Ok((TlsConfig::disabled(), Some(ConnectionWarning::TlsNotUsed)))
        );
        assert_eq!(
            settled(TlsMode::Prefer, Some("ca.pem")),
            Err(ConfigError::CaFileUnsupported)
        );
    }

    #[test]
    fn verify_ca_needs_the_authority_it_checks_against() {
        let (kept, warning) = settled(TlsMode::VerifyCa, Some("ca.pem")).expect("a mode that is taken");
        assert_eq!((kept.mode, warning), (TlsMode::VerifyCa, None));
        assert!(matches!(
            settled(TlsMode::VerifyCa, None),
            Err(ConfigError::CaFile {
                problem: CertificateFileProblem::NoCertificates,
                ..
            })
        ));
    }

    #[test]
    fn the_modes_a_form_offers_stay_as_they_are() {
        for mode in [TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull] {
            assert_eq!(
                settled(mode, None).map(|(kept, warning)| (kept.mode, warning)),
                Ok((mode, None))
            );
        }
        assert_eq!(settled(TlsMode::Strict, None), Err(ConfigError::UnsupportedTlsMode));
        for hidden in [TlsMode::Prefer, TlsMode::VerifyCa] {
            assert!(
                CAPABILITIES
                    .tls
                    .as_ref()
                    .is_some_and(|tls| !tls.modes.contains(&hidden))
            );
        }
    }
}
