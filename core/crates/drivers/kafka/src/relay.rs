use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rustls_pki_types::ServerName;
use tablepro_core::{DriverError, Transport, TransportStream};
use tablepro_net::LoopbackListener;
use tokio::io::AsyncWriteExt;
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::TlsConnector;

/// TLS the driver negotiates itself on a relayed stream, so it checks the
/// server against the system store and the CA file under the name the
/// connection names, never the loopback address rskafka dials.
#[derive(Clone)]
pub(crate) struct RelayTls {
    pub(crate) connector: TlsConnector,
    pub(crate) server_name: ServerName<'static>,
}

/// A loopback port rskafka dials for its one bootstrap broker, where each
/// stream it opens is a stream from the connection's transport, wrapped in
/// TLS here.
///
/// rskafka connects to broker addresses itself over TCP and takes no
/// stream of ours. An SSH route is either a Unix socket or reached only
/// through `Transport::open`, so relaying keeps every stream on the
/// transport: the forward, its keepalives and what it knows about a closed
/// stream all apply, and TLS still reaches the broker past the forward.
pub(crate) struct Relay {
    address: SocketAddr,
    accepting: JoinHandle<()>,
    failure: FailureSlot,
}

/// The last reason the relay could not reach the broker: the transport
/// failed to open a stream, or TLS on it failed. rskafka sees only a
/// closed socket, so this is what a connect reports instead.
#[derive(Debug, Clone, Default)]
pub(crate) struct FailureSlot(Arc<Mutex<Option<DriverError>>>);

impl FailureSlot {
    pub(crate) fn take(&self) -> Option<DriverError> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn note(&self, error: DriverError) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
    }
}

impl Relay {
    pub(crate) fn start(
        transport: Arc<dyn Transport>,
        tls: Option<RelayTls>,
        handshake_timeout: Duration,
    ) -> io::Result<Self> {
        let listener = LoopbackListener::bind()?;
        let address = listener.local_addr();
        let failure = FailureSlot::default();
        let slot = failure.clone();
        let accepting = tokio::spawn(async move {
            let mut streams = JoinSet::new();
            loop {
                match listener.accept().await {
                    Ok(inbound) => {
                        while streams.try_join_next().is_some() {}
                        streams.spawn(relay(
                            Box::new(inbound),
                            transport.clone(),
                            tls.clone(),
                            handshake_timeout,
                            slot.clone(),
                        ));
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the Kafka relay stopped taking streams");
                        break;
                    }
                }
            }
        });
        Ok(Self {
            address,
            accepting,
            failure,
        })
    }

    /// The bootstrap address rskafka dials: the loopback port, as a
    /// `host:port` string.
    pub(crate) fn bootstrap(&self) -> String {
        self.address.to_string()
    }

    pub(crate) fn failure(&self) -> &FailureSlot {
        &self.failure
    }
}

impl Drop for Relay {
    /// The streams it relays end with it.
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

async fn relay(
    mut inbound: Box<dyn TransportStream>,
    transport: Arc<dyn Transport>,
    tls: Option<RelayTls>,
    handshake_timeout: Duration,
    failure: FailureSlot,
) {
    let outbound = match transport.open().await {
        Ok(stream) => stream,
        Err(error) => {
            failure.note(DriverError::Transport(error));
            let _ = inbound.shutdown().await;
            return;
        }
    };
    let Some(tls) = tls else {
        let mut outbound = outbound;
        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
        return;
    };
    let handshake = tls.connector.connect(tls.server_name.clone(), outbound);
    let mut secured = match tokio::time::timeout(handshake_timeout, handshake).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
            note_tls(&failure, &error);
            let _ = inbound.shutdown().await;
            return;
        }
        Err(_) => {
            let _ = inbound.shutdown().await;
            return;
        }
    };
    if let Err(error) = tokio::io::copy_bidirectional(&mut inbound, &mut secured).await {
        note_tls(&failure, &error);
    }
}

fn note_tls(failure: &FailureSlot, error: &io::Error) {
    if let Some((failure_kind, detail)) = tablepro_net::tls::classify(error) {
        failure.note(DriverError::Tls {
            failure: failure_kind,
            detail,
        });
    }
}
