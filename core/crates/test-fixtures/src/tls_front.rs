use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::tls_server::{ClientCertificate, server_config};
use crate::{FixtureError, TestPki};

/// TLS in front of a server that speaks none, on a port of this machine:
/// what a proxy does for a server deployed behind one.
pub(crate) struct TlsFront {
    address: SocketAddr,
    serving: JoinHandle<()>,
}

impl TlsFront {
    pub(crate) async fn start(
        pki: &TestPki,
        client: ClientCertificate,
        behind: (String, u16),
    ) -> Result<Self, FixtureError> {
        let acceptor = TlsAcceptor::from(Arc::new(server_config(pki, client)?));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let serving = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let behind = behind.clone();
                tokio::spawn(async move {
                    // A refused handshake ends the stream, as a server's own would.
                    let Ok(mut client) = acceptor.accept(stream).await else {
                        return;
                    };
                    if let Ok(mut server) = TcpStream::connect(behind).await {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                    }
                });
            }
        });
        Ok(Self { address, serving })
    }

    pub(crate) fn port(&self) -> u16 {
        self.address.port()
    }
}

impl Drop for TlsFront {
    fn drop(&mut self) {
        self.serving.abort();
    }
}
