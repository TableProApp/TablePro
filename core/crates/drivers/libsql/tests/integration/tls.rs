//! The TLS conformance suite against a libSQL server behind a TLS proxy,
//! and what a refused token reads as.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{ClientIdentity, ConnectOptions, DatabaseDriver, ErrorCategory, TlsConfig, WorkspaceSettings};
use tablepro_driver_libsql::LibsqlDriver;
use tablepro_test_fixtures::{LibsqlFixture, PkiFile, TestPki};
use tablepro_test_support::conformance::{
    ClientIdentityEngine, ConformanceFailure, TlsConformanceEngine, test_liveness,
};
use tokio_util::sync::CancellationToken;

use crate::support::{direct, options_over, start, token};

pub struct LibsqlTlsEngine {
    fixture: LibsqlFixture,
    tls_port: u16,
    certificate_port: u16,
    ca: PathBuf,
    unrelated_ca: PathBuf,
    server_certificate: PathBuf,
}

impl LibsqlTlsEngine {
    fn from_fixture(fixture: LibsqlFixture) -> Result<Self, ConformanceFailure> {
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
            token(self.fixture.token()),
            tls,
            WorkspaceSettings::workspace(false),
            liveness,
        )
    }
}

#[async_trait]
impl TlsConformanceEngine for LibsqlTlsEngine {
    fn driver() -> Arc<dyn DatabaseDriver> {
        Arc::new(LibsqlDriver)
    }

    async fn start() -> Result<Self, ConformanceFailure> {
        Self::from_fixture(LibsqlFixture::start_tls().await.map_err(ConformanceFailure::setup)?)
    }

    async fn start_self_signed() -> Result<Self, ConformanceFailure> {
        let fixture = LibsqlFixture::start_tls_self_signed()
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

    /// The proxy closes a connection that opens with no handshake, and
    /// then completes the driver's own.
    fn plaintext_rejection_category(&self) -> ErrorCategory {
        ErrorCategory::Tls
    }
}

impl ClientIdentityEngine for LibsqlTlsEngine {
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
    use super::LibsqlTlsEngine;

    tablepro_test_support::tls_conformance_suite! {
        engine: LibsqlTlsEngine,
        client_identity: true,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_token_the_server_refuses_is_a_failed_sign_in() {
    let fixture = start().await;
    let liveness = test_liveness();
    let altered = format!("{}AAAA", &fixture.token()[..fixture.token().len() - 4]);

    for given in [String::new(), "not a token".to_owned(), altered] {
        let options = options_over(
            direct(fixture.host(), fixture.port(), &liveness),
            token(&given),
            TlsConfig::disabled(),
            WorkspaceSettings::workspace(false),
            liveness,
        );

        let outcome = LibsqlDriver.connect(options, CancellationToken::new()).await;

        assert!(
            matches!(&outcome, Err(error) if error.category() == ErrorCategory::Authentication),
            "the token {given:?} gave {:?}",
            outcome.err()
        );
    }
}
