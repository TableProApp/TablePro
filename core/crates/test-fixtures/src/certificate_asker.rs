use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::tls_server::{ClientCertificate, server_config};
use crate::{FixtureError, TestPki};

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
        let acceptor = TlsAcceptor::from(Arc::new(server_config(pki, ClientCertificate::Optional)?));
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
