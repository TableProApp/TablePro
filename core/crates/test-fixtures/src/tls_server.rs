//! TLS as a server on this machine serves it, from the test PKI.

use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};

use crate::{FixtureError, PkiFile, TestPki};

/// What the server makes of a client without a certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientCertificate {
    Optional,
    Required,
}

pub(crate) fn server_config(pki: &TestPki, client: ClientCertificate) -> Result<ServerConfig, FixtureError> {
    let certificates = |file| -> Result<Vec<CertificateDer<'static>>, FixtureError> {
        CertificateDer::pem_file_iter(pki.path(file))
            .and_then(Iterator::collect)
            .map_err(unreadable)
    };
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(certificates(PkiFile::Ca)?);
    let clients = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone());
    let clients = match client {
        ClientCertificate::Optional => clients.allow_unauthenticated(),
        ClientCertificate::Required => clients,
    }
    .build()
    .map_err(unreadable)?;
    let key = PrivateKeyDer::from_pem_file(pki.path(PkiFile::ServerKey)).map_err(unreadable)?;
    let chain = certificates(PkiFile::ServerCertificate)?;
    ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::DEFAULT_VERSIONS)
        .and_then(|versions| versions.with_client_cert_verifier(clients).with_single_cert(chain, key))
        .map_err(unreadable)
}

fn unreadable(error: impl std::error::Error + Send + Sync + 'static) -> FixtureError {
    std::io::Error::other(error).into()
}
