use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{ClientIdentity, ConnectOptions, DatabaseDriver, ErrorCategory, TlsConfig, WorkspaceSettings};
use tablepro_driver_oracle::OracleDriver;
use tablepro_test_fixtures::{OracleFixture, PkiFile, TestPki};
use tablepro_test_support::conformance::{
    ClientIdentityEngine, ConformanceFailure, TlsConformanceEngine, test_liveness,
};

use crate::support::{direct, options_over, password};

pub struct OracleTlsEngine {
    fixture: OracleFixture,
    tls_port: u16,
    certificate_port: u16,
    ca: PathBuf,
    unrelated_ca: PathBuf,
    server_certificate: PathBuf,
}

impl OracleTlsEngine {
    fn from_fixture(fixture: OracleFixture) -> Result<Self, ConformanceFailure> {
        let missing = || ConformanceFailure::setup("the fixture serves no TLS");
        Ok(Self {
            tls_port: fixture.tls_port().ok_or_else(missing)?,
            certificate_port: fixture.certificate_port().ok_or_else(missing)?,
            ca: fixture.pki().path(PkiFile::Ca),
            unrelated_ca: fixture.pki().path(PkiFile::UnrelatedCa),
            server_certificate: fixture.pki().path(PkiFile::ServerCertificate),
            fixture,
        })
    }

    fn options(&self, port: u16, tls: TlsConfig) -> ConnectOptions {
        let liveness = test_liveness();
        options_over(
            direct("127.0.0.1", port, &liveness),
            password(&self.fixture.password_credentials()),
            self.fixture.service(),
            tls,
            WorkspaceSettings::workspace(false),
            liveness,
        )
    }
}

#[async_trait]
impl TlsConformanceEngine for OracleTlsEngine {
    fn driver() -> Arc<dyn DatabaseDriver> {
        Arc::new(OracleDriver)
    }

    async fn start() -> Result<Self, ConformanceFailure> {
        Self::from_fixture(OracleFixture::start_tls().await.map_err(ConformanceFailure::setup)?)
    }

    async fn start_self_signed() -> Result<Self, ConformanceFailure> {
        let fixture = OracleFixture::start_tls_self_signed()
            .await
            .map_err(ConformanceFailure::setup)?;
        Self::from_fixture(fixture)
    }

    fn connect_options(&self, tls: TlsConfig) -> ConnectOptions {
        self.options(self.tls_port, tls)
    }

    fn ca_file(&self) -> &Path {
        &self.ca
    }

    fn unrelated_ca_file(&self) -> &Path {
        &self.unrelated_ca
    }

    fn server_certificate_file(&self) -> &Path {
        &self.server_certificate
    }

    fn served_name(&self) -> &str {
        TestPki::SERVER_NAMES[1]
    }

    fn plaintext_rejection_category(&self) -> ErrorCategory {
        ErrorCategory::Tls
    }
}

impl ClientIdentityEngine for OracleTlsEngine {
    fn client_identity(&self) -> ClientIdentity {
        ClientIdentity {
            certificate: self.fixture.pki().path(PkiFile::ClientCertificate),
            key: self.fixture.pki().path(PkiFile::ClientKey),
        }
    }

    fn certificate_connect_options(&self, tls: TlsConfig) -> ConnectOptions {
        self.options(self.certificate_port, tls)
    }
}

mod suite {
    use super::OracleTlsEngine;

    tablepro_test_support::tls_conformance_suite! {
        engine: OracleTlsEngine,
        client_identity: true,
    }
}
