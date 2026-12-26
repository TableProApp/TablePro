use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use rustls::ClientConfig;
use rustls_pki_types::ServerName;
use tablepro_core::TransportStream;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

type Raw = Box<dyn TransportStream>;

#[derive(Debug, Clone)]
pub(crate) struct TlsPlan {
    pub(crate) config: Arc<ClientConfig>,
    pub(crate) server_name: ServerName<'static>,
    // A name the person gave stands for every server a redirect leads to.
    pub(crate) name_is_given: bool,
}

impl TlsPlan {
    pub(crate) fn follow(&mut self, host: &str) {
        if !self.name_is_given
            && let Ok(name) = ServerName::try_from(host.to_owned())
        {
            self.server_name = name;
        }
    }

    async fn handshake(&self, stream: Raw) -> io::Result<Upstream> {
        let connector = TlsConnector::from(self.config.clone());
        let stream = connector.connect(self.server_name.clone(), stream).await?;
        Ok(Upstream::Tls(Box::new(stream)))
    }
}

// The server's end of the relay.
pub(crate) enum Upstream {
    Plain(Raw),
    Tls(Box<TlsStream<Raw>>),
}

impl Upstream {
    pub(crate) async fn new(stream: Raw, tls: Option<&TlsPlan>) -> io::Result<Self> {
        match tls {
            Some(plan) => plan.handshake(stream).await,
            None => Ok(Self::Plain(stream)),
        }
    }

    // The listener hands the socket to a server process that shares none of its TLS state.
    pub(crate) async fn handshake_again(self, tls: Option<&TlsPlan>) -> io::Result<Self> {
        match (self, tls) {
            (Self::Tls(stream), Some(plan)) => plan.handshake(stream.into_inner().0).await,
            (upstream, _) => Ok(upstream),
        }
    }
}

impl AsyncRead for Upstream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Upstream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}
