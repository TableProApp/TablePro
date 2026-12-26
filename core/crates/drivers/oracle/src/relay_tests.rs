use std::collections::VecDeque;

use async_trait::async_trait;
use tablepro_core::{NetworkEndpoint, TlsFailure, TransportKind, TransportRoute};
use tokio::io::DuplexStream;

use super::*;
use crate::tns::tests::{narrow, wide};
use crate::tns::{CONNECT, Lengths, RESEND};

const VERSION_319: [u8; 2] = 319_u16.to_be_bytes();

// Hands out prepared streams, one per open.
#[derive(Debug)]
struct Prepared {
    service: NetworkEndpoint,
    streams: Arc<Mutex<VecDeque<DuplexStream>>>,
}

impl Prepared {
    fn new(streams: impl IntoIterator<Item = DuplexStream>) -> Self {
        Self {
            service: NetworkEndpoint::new("scan.example.com", 1521).unwrap(),
            streams: Arc::new(Mutex::new(streams.into_iter().collect())),
        }
    }
}

#[async_trait]
impl Transport for Prepared {
    fn service_endpoint(&self) -> &NetworkEndpoint {
        &self.service
    }

    fn kind(&self) -> TransportKind {
        TransportKind::SshForward {
            destination: "bastion".to_owned(),
        }
    }

    fn route(&self) -> TransportRoute {
        unreachable!("the relay opens streams and never asks for the route")
    }

    async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
        Ok(Box::new(self.streams.lock().unwrap().pop_front().unwrap()))
    }

    async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
        Ok(Arc::new(Self {
            service: endpoint,
            streams: self.streams.clone(),
        }))
    }

    async fn explain_closed_stream(&self) -> Option<TransportError> {
        None
    }
}

fn exchange() -> (Exchange, mpsc::UnboundedSender<()>) {
    let (breaks, requested) = mpsc::unbounded_channel();
    let exchange = Exchange {
        port: 4000,
        tls: None,
        breaks: requested,
    };
    (exchange, breaks)
}

async fn expect(stream: &mut DuplexStream, bytes: &[u8]) {
    let mut read = vec![0; bytes.len()];
    stream.read_exact(&mut read).await.unwrap();
    assert_eq!(read, bytes);
}

#[tokio::test]
async fn a_break_waits_for_the_packet_the_client_is_sending() {
    let (mut client, relayed) = tokio::io::duplex(1024);
    let (mut server, upstream) = tokio::io::duplex(1024);
    let (mut exchange, breaks) = exchange();
    let transport = Prepared::new([upstream]);
    let running = tokio::spawn(async move { exchange.run(relayed, &transport).await.map(|next| next.is_none()) });

    let connect = narrow(CONNECT, 0, b"connect");
    client.write_all(&connect).await.unwrap();
    expect(&mut server, &connect).await;
    let accept = narrow(ACCEPT, 0, &VERSION_319);
    server.write_all(&accept).await.unwrap();
    expect(&mut client, &accept).await;

    let call = wide(DATA, b"a statement");
    client.write_all(&call[..9]).await.unwrap();
    tokio::task::yield_now().await;
    breaks.send(()).unwrap();
    expect(&mut server, &BREAK).await;
    client.write_all(&call[9..]).await.unwrap();
    expect(&mut server, &call).await;
    breaks.send(()).unwrap();
    expect(&mut server, &BREAK).await;

    server.write_all(b"any answer").await.unwrap();
    expect(&mut client, b"any answer").await;
    drop(client);
    assert_eq!(running.await.unwrap(), Ok(true));
}

#[tokio::test]
async fn a_redirect_brings_the_client_back_and_goes_through_the_transport() {
    let (mut client, relayed) = tokio::io::duplex(1024);
    let (mut server, upstream) = tokio::io::duplex(1024);
    let (mut exchange, _breaks) = exchange();
    let transport = Prepared::new([upstream]);
    let running = tokio::spawn(async move {
        let next = exchange.run(relayed, &transport).await.unwrap().unwrap();
        next.service_endpoint().clone()
    });

    let connect_data = b"\0(DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME=x)))";
    let mut body = vec![0, 0];
    body.extend_from_slice(b"(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.7)(PORT=1530))");
    body.extend_from_slice(connect_data);
    let length = u16::try_from(body.len() - 2).unwrap().to_be_bytes();
    server.write_all(&narrow(REDIRECT, 0, &length)).await.unwrap();
    server.write_all(&narrow(DATA, 0, &body)).await.unwrap();

    let mut reader = PacketReader::new();
    let redirect = reader.next(&mut client).await.unwrap().unwrap();
    let data = reader.next(&mut client).await.unwrap().unwrap();

    assert_eq!(redirect.kind(), REDIRECT);
    let (endpoint, kept) = data.redirect_target().unwrap();
    assert_eq!(endpoint, NetworkEndpoint::new("127.0.0.1", 4000).unwrap());
    assert_eq!(kept, connect_data);
    assert_eq!(running.await.unwrap(), NetworkEndpoint::new("10.0.0.7", 1530).unwrap());
}

#[tokio::test]
async fn a_redirect_that_names_no_address_fails_the_connect() {
    let (_client, relayed) = tokio::io::duplex(1024);
    let (mut server, upstream) = tokio::io::duplex(1024);
    let (mut exchange, _breaks) = exchange();
    server.write_all(&narrow(REDIRECT, 0, &[0, 3])).await.unwrap();
    server.write_all(&narrow(DATA, 0, b"\0\0abc")).await.unwrap();

    let outcome = exchange.run(relayed, &Prepared::new([upstream])).await;

    assert!(matches!(outcome, Err(DriverError::Protocol(_))));
}

#[tokio::test]
async fn what_the_server_sends_right_after_accepting_is_not_lost() {
    let (mut client, relayed) = tokio::io::duplex(1024);
    let (mut server, upstream) = tokio::io::duplex(1024);
    let (mut exchange, _breaks) = exchange();
    let mut sent = narrow(ACCEPT, 0, &VERSION_319);
    sent.extend(wide(DATA, b"early"));
    server.write_all(&sent).await.unwrap();
    let transport = Prepared::new([upstream]);
    let _running = tokio::spawn(async move { exchange.run(relayed, &transport).await.is_ok() });

    expect(&mut client, &sent).await;
}

#[tokio::test]
async fn a_server_that_hangs_up_is_a_lost_connection() {
    let (_client, relayed) = tokio::io::duplex(1024);
    let (server, upstream) = tokio::io::duplex(1024);
    let (mut exchange, _breaks) = exchange();
    drop(server);

    let outcome = exchange.run(relayed, &Prepared::new([upstream])).await;

    assert!(matches!(outcome, Err(DriverError::ConnectionLost { .. })));
}

mod tls {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::{ClientConfig, RootCertStore, ServerConfig};
    use tokio_rustls::TlsAcceptor;

    use super::*;

    fn acceptor_and_plan(trusted: bool) -> (TlsAcceptor, TlsPlan) {
        let issued = rcgen::generate_simple_self_signed(vec!["scan.example.com".to_owned()]).unwrap();
        let certificate = issued.cert.der().clone();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(issued.signing_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let server = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(rustls::DEFAULT_VERSIONS)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.clone()], key)
            .unwrap();
        let mut roots = RootCertStore::empty();
        if trusted {
            roots.add(certificate).unwrap();
        }
        let config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::DEFAULT_VERSIONS)
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let plan = TlsPlan {
            config: Arc::new(config),
            server_name: "scan.example.com".try_into().unwrap(),
        };
        (TlsAcceptor::from(Arc::new(server)), plan)
    }

    #[tokio::test]
    async fn a_resend_that_asks_for_it_gets_a_second_handshake_the_client_never_sees() {
        let (mut client, relayed) = tokio::io::duplex(4096);
        let (server, upstream) = tokio::io::duplex(64 * 1024);
        let (mut exchange, _breaks) = exchange();
        let (acceptor, plan) = acceptor_and_plan(true);
        exchange.tls = Some(plan);
        let transport = Prepared::new([upstream]);
        let _running = tokio::spawn(async move { exchange.run(relayed, &transport).await.is_ok() });

        let mut first = acceptor.accept(server).await.unwrap();
        first.write_all(&narrow(RESEND, 0x08, b"")).await.unwrap();
        first.flush().await.unwrap();
        let mut second = acceptor.accept(first.into_inner().0).await.unwrap();

        expect(&mut client, &narrow(RESEND, 0, b"")).await;
        let connect = narrow(CONNECT, 0, b"again");
        client.write_all(&connect).await.unwrap();
        let mut reader = PacketReader::new();
        reader.set_lengths(Lengths::Narrow);
        let received = reader.next(&mut second).await.unwrap().unwrap();
        assert_eq!(received.bytes(), connect);
    }

    #[tokio::test]
    async fn a_certificate_nobody_trusts_is_a_typed_tls_failure() {
        let (_client, relayed) = tokio::io::duplex(1024);
        let (server, upstream) = tokio::io::duplex(64 * 1024);
        let (mut exchange, _breaks) = exchange();
        let (acceptor, plan) = acceptor_and_plan(false);
        exchange.tls = Some(plan);
        tokio::spawn(async move { acceptor.accept(server).await.is_ok() });

        let outcome = exchange.run(relayed, &Prepared::new([upstream])).await;

        assert!(matches!(
            outcome,
            Err(DriverError::Tls {
                failure: TlsFailure::UnknownIssuer,
                ..
            })
        ));
    }
}
