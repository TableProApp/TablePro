use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::{FixtureError, PkiFile, TestPki};

/// A server on this machine that asks for a client certificate, ends the
/// TLS handshake without one and closes the socket without a word. It is
/// what a client meets when a TLS 1.3 server refuses a missing
/// certificate and its alert is lost with the socket.
pub struct CertificateAsker {
    address: SocketAddr,
    serving: JoinHandle<()>,
}

impl CertificateAsker {
    pub async fn start(pki: &TestPki) -> Result<Self, FixtureError> {
        let acceptor = TlsAcceptor::from(Arc::new(config(pki)?));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let serving = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move { drop(acceptor.accept(stream).await) });
            }
        });
        Ok(Self { address, serving })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for CertificateAsker {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

fn config(pki: &TestPki) -> Result<ServerConfig, FixtureError> {
    let certificates = |file| -> Result<Vec<CertificateDer<'static>>, FixtureError> {
        CertificateDer::pem_file_iter(pki.path(file))
            .and_then(Iterator::collect)
            .map_err(unreadable)
    };
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(certificates(PkiFile::Ca)?);
    let clients = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .allow_unauthenticated()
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
