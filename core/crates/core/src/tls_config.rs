use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustls_pki_types::ServerName;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ClientIdentity, ConfigError, ServerNameOverride, TlsCapabilities, TlsMode, TransportClass};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsConfig {
    pub mode: TlsMode,
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
    #[serde(default)]
    pub client_identity: Option<ClientIdentity>,
    #[serde(default)]
    pub server_name: Option<String>,
    // Keys a newer build wrote, kept and written back.
    #[serde(flatten)]
    pub unknown: BTreeMap<String, Value>,
}

impl TlsConfig {
    pub fn verify_full() -> Self {
        Self::with_mode(TlsMode::VerifyFull)
    }

    pub fn disabled() -> Self {
        Self::with_mode(TlsMode::Disable)
    }

    fn with_mode(mode: TlsMode) -> Self {
        Self {
            mode,
            ca_file: None,
            client_identity: None,
            server_name: None,
            unknown: BTreeMap::new(),
        }
    }

    pub fn validate(&self, caps: &TlsCapabilities, route: TransportClass) -> Result<(), ConfigError> {
        // The drivers that check a chain without the server's name take Verify CA before they ask here. For the others it
        // is refused rather than run as another mode.
        if self.mode == TlsMode::VerifyCa || !caps.modes.contains(&self.mode) {
            return Err(ConfigError::UnsupportedTlsMode);
        }
        let encrypted = self.mode.encrypts();
        if let Some(ca_file) = &self.ca_file {
            // Require checks no certificate, so a CA file there would be
            // taken and never read, where libpq and the mysql client
            // verify against it.
            if !(caps.ca_file && self.mode.verifies_certificate()) {
                return Err(ConfigError::CaFileUnsupported);
            }
            require_absolute(ca_file)?;
        }
        if let Some(identity) = &self.client_identity {
            if !(caps.client_identity && encrypted) {
                return Err(ConfigError::ClientIdentityUnsupported);
            }
            validate_identity(identity)?;
        }
        if let Some(server_name) = &self.server_name {
            validate_server_name(server_name, caps.server_name_override, route)?;
        }
        Ok(())
    }
}

fn require_absolute(path: &Path) -> Result<(), ConfigError> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err(ConfigError::RelativePath)
    }
}

fn validate_identity(identity: &ClientIdentity) -> Result<(), ConfigError> {
    if identity.certificate.as_os_str().is_empty() || identity.key.as_os_str().is_empty() {
        return Err(ConfigError::ClientIdentityIncomplete);
    }
    require_absolute(&identity.certificate)?;
    require_absolute(&identity.key)
}

fn validate_server_name(
    server_name: &str,
    coverage: ServerNameOverride,
    route: TransportClass,
) -> Result<(), ConfigError> {
    if ServerName::try_from(server_name).is_err() {
        return Err(ConfigError::InvalidServerName);
    }
    match (coverage, route) {
        // A driver that names the host it dials can name another only where it dials a socket path.
        (ServerNameOverride::AnyRoute, _)
        | (ServerNameOverride::SshForwardOnly, TransportClass::SshForward | TransportClass::LocalSocket) => Ok(()),
        (ServerNameOverride::SshForwardOnly | ServerNameOverride::Unsupported, _) => {
            Err(ConfigError::ServerNameOverrideUnsupported { route })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_MODES: &[TlsMode] = &[TlsMode::Disable, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyFull];
    const MSSQL_MODES: &[TlsMode] = &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull, TlsMode::Strict];
    const ROUTES: [TransportClass; 2] = [TransportClass::DirectTcp, TransportClass::SshForward];

    const POSTGRES: TlsCapabilities = TlsCapabilities {
        modes: ALL_MODES,
        default_mode: TlsMode::Prefer,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    };
    const MYSQL: TlsCapabilities = TlsCapabilities {
        server_name_override: ServerNameOverride::SshForwardOnly,
        ..POSTGRES
    };
    const MSSQL: TlsCapabilities = TlsCapabilities {
        modes: MSSQL_MODES,
        default_mode: TlsMode::VerifyFull,
        client_identity: false,
        ..POSTGRES
    };
    const VERIFY_ONLY: TlsCapabilities = TlsCapabilities {
        modes: &[TlsMode::VerifyFull],
        default_mode: TlsMode::VerifyFull,
        tls_ports: &[],
        ca_file: false,
        client_identity: false,
        server_name_override: ServerNameOverride::Unsupported,
    };

    fn with_server_name(name: &str) -> TlsConfig {
        TlsConfig {
            server_name: Some(name.to_owned()),
            ..TlsConfig::verify_full()
        }
    }

    /// A path from the root as an absolute one on this platform: Windows
    /// needs a drive.
    fn absolute(path: &str) -> PathBuf {
        match cfg!(windows) && path.starts_with('/') {
            true => PathBuf::from(format!("C:{path}")),
            false => PathBuf::from(path),
        }
    }

    fn with_ca_file(mode: TlsMode, path: &str) -> TlsConfig {
        TlsConfig {
            ca_file: Some(absolute(path)),
            ..TlsConfig::with_mode(mode)
        }
    }

    fn with_identity(certificate: &str, key: &str) -> TlsConfig {
        TlsConfig {
            client_identity: Some(ClientIdentity {
                certificate: absolute(certificate),
                key: absolute(key),
            }),
            ..TlsConfig::verify_full()
        }
    }

    #[test]
    fn every_mode_an_engine_offers_validates_on_every_route() {
        for caps in [POSTGRES, MYSQL, MSSQL] {
            for mode in caps.modes {
                for route in ROUTES {
                    let config = TlsConfig {
                        mode: *mode,
                        ..TlsConfig::disabled()
                    };
                    assert_eq!(config.validate(&caps, route), Ok(()), "{mode:?} {caps:?} {route:?}");
                }
            }
        }
    }

    type Case = (
        &'static str,
        TlsConfig,
        TlsCapabilities,
        TransportClass,
        Result<(), ConfigError>,
    );

    fn assert_validates(cases: Vec<Case>) {
        for (name, config, caps, route, expected) in cases {
            assert_eq!(config.validate(&caps, route), expected, "{name}");
        }
    }

    #[test]
    fn modes_and_server_names_follow_the_capabilities_and_route() {
        assert_validates(vec![
            (
                "mode outside the capabilities",
                TlsConfig {
                    mode: TlsMode::Require,
                    ..TlsConfig::disabled()
                },
                VERIFY_ONLY,
                TransportClass::DirectTcp,
                Err(ConfigError::UnsupportedTlsMode),
            ),
            (
                "mysql server name over direct tcp",
                with_server_name("db.internal"),
                MYSQL,
                TransportClass::DirectTcp,
                Err(ConfigError::ServerNameOverrideUnsupported {
                    route: TransportClass::DirectTcp,
                }),
            ),
            (
                "mysql server name over an ssh forward",
                with_server_name("db.internal"),
                MYSQL,
                TransportClass::SshForward,
                Ok(()),
            ),
            (
                "mysql server name over its local socket",
                with_server_name("db.internal"),
                MYSQL,
                TransportClass::LocalSocket,
                Ok(()),
            ),
            (
                "postgres server name over direct tcp",
                with_server_name("db.internal"),
                POSTGRES,
                TransportClass::DirectTcp,
                Ok(()),
            ),
            (
                "server name without override support",
                with_server_name("db.internal"),
                VERIFY_ONLY,
                TransportClass::SshForward,
                Err(ConfigError::ServerNameOverrideUnsupported {
                    route: TransportClass::SshForward,
                }),
            ),
        ]);
    }

    #[test]
    fn client_identities_follow_the_capabilities() {
        assert_validates(vec![
            (
                "mssql client identity",
                with_identity("/etc/tls/client.pem", "/etc/tls/client.key"),
                MSSQL,
                TransportClass::DirectTcp,
                Err(ConfigError::ClientIdentityUnsupported),
            ),
            (
                "postgres client identity",
                with_identity("/etc/tls/client.pem", "/etc/tls/client.key"),
                POSTGRES,
                TransportClass::DirectTcp,
                Ok(()),
            ),
            (
                "client identity with tls disabled",
                TlsConfig {
                    mode: TlsMode::Disable,
                    ..with_identity("/etc/tls/client.pem", "/etc/tls/client.key")
                },
                POSTGRES,
                TransportClass::DirectTcp,
                Err(ConfigError::ClientIdentityUnsupported),
            ),
            (
                "identity with a missing key",
                with_identity("/etc/tls/client.pem", ""),
                POSTGRES,
                TransportClass::DirectTcp,
                Err(ConfigError::ClientIdentityIncomplete),
            ),
            (
                "identity with a relative key",
                with_identity("/etc/tls/client.pem", "client.key"),
                POSTGRES,
                TransportClass::DirectTcp,
                Err(ConfigError::RelativePath),
            ),
        ]);
    }

    #[test]
    fn ca_files_follow_the_capabilities() {
        assert_validates(vec![
            (
                "ca file with tls disabled",
                with_ca_file(TlsMode::Disable, "/etc/tls/ca.pem"),
                POSTGRES,
                TransportClass::DirectTcp,
                Err(ConfigError::CaFileUnsupported),
            ),
            (
                "ca file without support",
                with_ca_file(TlsMode::VerifyFull, "/etc/tls/ca.pem"),
                VERIFY_ONLY,
                TransportClass::DirectTcp,
                Err(ConfigError::CaFileUnsupported),
            ),
            (
                "relative ca file",
                with_ca_file(TlsMode::VerifyFull, "certs/ca.pem"),
                MSSQL,
                TransportClass::DirectTcp,
                Err(ConfigError::RelativePath),
            ),
            (
                "ca file with prefer, which checks no certificate",
                with_ca_file(TlsMode::Prefer, "/etc/tls/ca.pem"),
                POSTGRES,
                TransportClass::DirectTcp,
                Err(ConfigError::CaFileUnsupported),
            ),
            (
                "ca file with require, which checks no certificate",
                with_ca_file(TlsMode::Require, "/etc/tls/ca.pem"),
                MSSQL,
                TransportClass::SshForward,
                Err(ConfigError::CaFileUnsupported),
            ),
            (
                "absolute ca file",
                with_ca_file(TlsMode::VerifyFull, "/etc/tls/ca.pem"),
                MSSQL,
                TransportClass::SshForward,
                Ok(()),
            ),
            (
                "ca file with strict, which checks the certificate",
                with_ca_file(TlsMode::Strict, "/etc/tls/ca.pem"),
                MSSQL,
                TransportClass::DirectTcp,
                Ok(()),
            ),
        ]);
    }

    #[test]
    fn strict_is_refused_by_an_engine_that_does_not_offer_it() {
        let strict = TlsConfig {
            mode: TlsMode::Strict,
            ..TlsConfig::disabled()
        };

        assert_eq!(
            strict.validate(&POSTGRES, TransportClass::DirectTcp),
            Err(ConfigError::UnsupportedTlsMode)
        );
        assert_eq!(strict.validate(&MSSQL, TransportClass::SshForward), Ok(()));
    }

    #[test]
    fn verify_ca_is_refused_even_by_an_engine_that_lists_it() {
        const LISTS_VERIFY_CA: TlsCapabilities = TlsCapabilities {
            modes: &[TlsMode::VerifyCa, TlsMode::VerifyFull],
            ..POSTGRES
        };
        let config = TlsConfig {
            mode: TlsMode::VerifyCa,
            ..TlsConfig::disabled()
        };

        for caps in [POSTGRES, LISTS_VERIFY_CA] {
            assert_eq!(
                config.validate(&caps, TransportClass::DirectTcp),
                Err(ConfigError::UnsupportedTlsMode)
            );
        }
    }

    #[test]
    fn a_key_a_newer_build_wrote_is_kept() {
        let config: TlsConfig = serde_json::from_str(r#"{"mode":"require","pinned":"sha256/abc"}"#).unwrap();

        assert_eq!(config.unknown.get("pinned"), Some(&Value::from("sha256/abc")));
        assert_eq!(
            serde_json::to_value(&config).unwrap()["pinned"],
            Value::from("sha256/abc")
        );
    }

    #[test]
    fn invalid_server_name_is_config_error() {
        for name in ["", "has space.example.com", "double..dot.example.com"] {
            assert_eq!(
                with_server_name(name).validate(&POSTGRES, TransportClass::DirectTcp),
                Err(ConfigError::InvalidServerName),
                "{name:?}"
            );
        }
        for name in ["db.example.com", "10.0.0.5", "::1"] {
            assert_eq!(
                with_server_name(name).validate(&POSTGRES, TransportClass::DirectTcp),
                Ok(()),
                "{name:?}"
            );
        }
    }

    #[test]
    fn serde_round_trip_keeps_optional_fields() {
        let config = TlsConfig {
            mode: TlsMode::VerifyFull,
            ca_file: Some(PathBuf::from("/etc/tls/ca.pem")),
            client_identity: Some(ClientIdentity {
                certificate: PathBuf::from("/etc/tls/client.pem"),
                key: PathBuf::from("/etc/tls/client.key"),
            }),
            server_name: Some("db.internal".to_owned()),
            unknown: BTreeMap::new(),
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""mode":"verify_full""#), "{json}");
        assert_eq!(serde_json::from_str::<TlsConfig>(&json).unwrap(), config);

        let minimal: TlsConfig = serde_json::from_str(r#"{"mode":"require"}"#).unwrap();
        assert_eq!(
            minimal,
            TlsConfig {
                mode: TlsMode::Require,
                ..TlsConfig::disabled()
            }
        );
    }
}
