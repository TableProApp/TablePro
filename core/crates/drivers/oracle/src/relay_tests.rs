use std::collections::VecDeque;

use async_trait::async_trait;
use tablepro_core::{LivenessPolicy, TlsFailure, TransportKind, TransportRoute};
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
        encryption: OracleEncryption::Accepted,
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
    expect(&mut server, &break_packet(Lengths::Wide)).await;
    client.write_all(&call[9..]).await.unwrap();
    expect(&mut server, &call).await;
    breaks.send(()).unwrap();
    expect(&mut server, &break_packet(Lengths::Wide)).await;

    server.write_all(b"any answer").await.unwrap();
    expect(&mut client, b"any answer").await;
    drop(client);
    assert_eq!(running.await.unwrap(), Ok(true));
}

#[tokio::test]
async fn a_break_has_the_short_length_an_older_server_reads() {
    let (mut client, relayed) = tokio::io::duplex(1024);
    let (mut server, upstream) = tokio::io::duplex(1024);
    let (mut exchange, breaks) = exchange();
    let transport = Prepared::new([upstream]);
    let _running = tokio::spawn(async move { exchange.run(relayed, &transport).await.is_ok() });
    // 11.2 answers with 314.
    let accept = narrow(ACCEPT, 0, &314_u16.to_be_bytes());
    server.write_all(&accept).await.unwrap();
    expect(&mut client, &accept).await;

    breaks.send(()).unwrap();

    expect(&mut server, &narrow(12, 0, &[1, 0, 3])).await;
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
    let redirect = data.redirect_target().unwrap();
    assert_eq!(redirect.endpoint, NetworkEndpoint::new("127.0.0.1", 4000).unwrap());
    assert_eq!(redirect.connect_data, connect_data);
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

    assert_eq!(outcome.err(), Some(not_followed(None, RedirectProblem::Unreadable)));
}

fn redirect_packets(protocol: &str, target: &NetworkEndpoint) -> Vec<u8> {
    let (host, port) = (target.host(), target.port());
    let address = format!("(ADDRESS=(PROTOCOL={protocol})(HOST={host})(PORT={port}))\0(CONNECT_DATA=)");
    let length = u16::try_from(address.len()).unwrap().to_be_bytes();
    let body = [&[0, 0], address.as_bytes()].concat();
    [narrow(REDIRECT, 0, &length), narrow(DATA, 0, &body)].concat()
}

#[tokio::test]
async fn a_redirect_that_leads_nowhere_names_its_target() {
    let target = NetworkEndpoint::new("node2.example.com", 2484).unwrap();
    let near = NetworkEndpoint::new("127.0.0.1", 50_000).unwrap();
    let tunnel = tablepro_net::DirectTcpTransport::tunnelled(near, &LivenessPolicy::DESKTOP);
    for (protocol, problem) in [
        ("TCPS", RedirectProblem::NeedsTls),
        ("TCP", RedirectProblem::NotForwarded),
    ] {
        let (_client, relayed) = tokio::io::duplex(1024);
        let (mut server, upstream) = tokio::io::duplex(1024);
        let (mut exchange, _breaks) = exchange();
        server.write_all(&redirect_packets(protocol, &target)).await.unwrap();
        let transport = Tunnelled(Prepared::new([upstream]), tunnel.clone());

        let outcome = exchange.run(relayed, &transport).await;

        assert_eq!(outcome.err(), Some(not_followed(Some(target.clone()), problem)));
    }
}

// Opens prepared streams, and answers a redirect as the near end of a tunnel.
#[derive(Debug)]
struct Tunnelled(Prepared, tablepro_net::DirectTcpTransport);

#[async_trait]
impl Transport for Tunnelled {
    fn service_endpoint(&self) -> &NetworkEndpoint {
        self.0.service_endpoint()
    }

    fn kind(&self) -> TransportKind {
        self.0.kind()
    }

    fn route(&self) -> TransportRoute {
        self.0.route()
    }

    async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
        self.0.open().await
    }

    async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
        self.1.reroute(endpoint).await
    }

    async fn explain_closed_stream(&self) -> Option<TransportError> {
        None
    }
}

#[tokio::test]
async fn listeners_that_send_a_login_round_are_left() {
    let target = NetworkEndpoint::new("node.example.com", 1521).unwrap();
    let (mut servers, mut streams) = (Vec::new(), Vec::new());
    for _ in 0..=MAX_REDIRECTS {
        let (mut server, upstream) = tokio::io::duplex(1024);
        server.write_all(&redirect_packets("TCP", &target)).await.unwrap();
        servers.push(server);
        streams.push(upstream);
    }
    let listener = LoopbackListener::bind().unwrap();
    let address = listener.local_addr();
    let (exchange, _breaks) = exchange();
    let carrying = tokio::spawn(carry(listener, Arc::new(Prepared::new(streams)), exchange));

    for _ in 0..=MAX_REDIRECTS {
        let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut reader = PacketReader::new();
        assert!(reader.next(&mut client).await.unwrap().is_some());
        assert!(reader.next(&mut client).await.unwrap().is_some());
    }

    let ended = carrying.await.unwrap();
    assert_eq!(ended.err(), Some(not_followed(Some(target), RedirectProblem::TooMany)));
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
            name_is_given: false,
        };
        (TlsAcceptor::from(Arc::new(server)), plan)
    }

    #[test]
    fn a_certificate_is_checked_against_the_server_a_redirect_leads_to() {
        let (_, mut plan) = acceptor_and_plan(true);
        plan.follow("node2.example.com");
        assert_eq!(plan.server_name, "node2.example.com".try_into().unwrap());

        plan.name_is_given = true;
        plan.follow("node3.example.com");
        assert_eq!(plan.server_name, "node2.example.com".try_into().unwrap());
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

mod encryption {
    use super::*;
    use crate::network_encryption::tests::Peer;

    const FAST_LOGIN: usize = 41;

    fn accept(security: [u8; 2]) -> Vec<u8> {
        let mut body = vec![0; 37];
        body[..2].copy_from_slice(&VERSION_319);
        body[14..16].copy_from_slice(&security);
        body[24..28].copy_from_slice(&8192_u32.to_be_bytes());
        body[FAST_LOGIN - 8] = 0x12;
        narrow(ACCEPT, 0, &body)
    }

    fn data(payload: &[u8]) -> Vec<u8> {
        data_packet([0; 2], payload, Lengths::Wide).unwrap()
    }

    async fn next(reader: &mut PacketReader, stream: &mut DuplexStream) -> Packet {
        reader.next(stream).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn a_packet_nobody_sealed_ends_the_connection() {
        const REFUSE: u8 = 4;
        let (mut client, relayed) = tokio::io::duplex(64 * 1024);
        let (mut server, upstream) = tokio::io::duplex(64 * 1024);
        let (mut exchange, _breaks) = exchange();
        let transport = Prepared::new([upstream]);
        let running = tokio::spawn(async move { exchange.run(relayed, &transport).await });
        let (mut to_client, mut to_server) = (PacketReader::new(), PacketReader::new());
        server.write_all(&accept([0x11, 0])).await.unwrap();
        to_server.set_lengths(Lengths::Wide);
        next(&mut to_server, &mut server).await;
        let peer = Peer::new();
        server.write_all(&data(&peer.answer())).await.unwrap();
        next(&mut to_server, &mut server).await;
        next(&mut to_client, &mut client).await;

        server.write_all(&wide(REFUSE, b"an answer")).await.unwrap();

        assert!(matches!(running.await.unwrap(), Err(DriverError::Protocol(_))));
        let mut seen = Vec::new();
        client.read_to_end(&mut seen).await.unwrap();
        assert!(seen.is_empty(), "the client read a packet nobody sealed");
    }

    #[tokio::test]
    async fn the_client_sees_a_server_that_asked_for_nothing() {
        let (mut client, relayed) = tokio::io::duplex(64 * 1024);
        let (mut server, upstream) = tokio::io::duplex(64 * 1024);
        let (mut exchange, _breaks) = exchange();
        let transport = Prepared::new([upstream]);
        let _running = tokio::spawn(async move { exchange.run(relayed, &transport).await.is_ok() });
        let (mut to_client, mut to_server) = (PacketReader::new(), PacketReader::new());

        let mut connect = vec![0; 66];
        connect[24..26].copy_from_slice(&[0x84, 0x84]);
        client.write_all(&narrow(CONNECT, 0, &connect)).await.unwrap();
        let connect = next(&mut to_server, &mut server).await;
        assert_eq!(connect.bytes()[32..34], [0x81, 0x81]);

        server.write_all(&accept([0x11, 0])).await.unwrap();
        to_server.set_lengths(Lengths::Wide);
        next(&mut to_server, &mut server).await;
        let peer = Peer::new();
        for piece in peer.answer().chunks(200) {
            server.write_all(&data(piece)).await.unwrap();
        }
        let key = next(&mut to_server, &mut server).await;
        let (mut seal, mut unseal) = peer.take_key(key.data().unwrap().1);

        let accepted = next(&mut to_client, &mut client).await;
        assert_eq!((accepted.bytes()[22], accepted.bytes()[FAST_LOGIN]), (0x01, 0x02));
        to_client.set_lengths(Lengths::Wide);

        client.write_all(&data(b"a statement")).await.unwrap();
        let sent = next(&mut to_server, &mut server).await;
        assert_eq!(unseal.unseal(sent.data().unwrap().1).unwrap(), b"a statement");
        server.write_all(&data(&seal.seal(b"a row").unwrap())).await.unwrap();
        let read = next(&mut to_client, &mut client).await;
        assert_eq!(read.bytes(), data(b"a row"));

        // A full packet no longer fits once it is sealed.
        client.write_all(&data(&[5; 8182])).await.unwrap();
        let mut whole = Vec::new();
        while whole.len() < 8182 {
            let piece = next(&mut to_server, &mut server).await;
            assert!(piece.bytes().len() <= 8192);
            whole.extend(unseal.unseal(piece.data().unwrap().1).unwrap());
        }
        assert_eq!(whole, [5; 8182]);
    }

    #[tokio::test]
    async fn a_connection_that_requires_it_stops_at_a_server_without_it() {
        for security in [[0, 0], [0x04, 0], [0x01, 0x08], [0x05, 0]] {
            let (mut client, relayed) = tokio::io::duplex(1024);
            let (mut server, upstream) = tokio::io::duplex(1024);
            let (mut exchange, _breaks) = exchange();
            exchange.encryption = OracleEncryption::Required;
            server.write_all(&accept(security)).await.unwrap();

            let outcome = exchange.run(relayed, &Prepared::new([upstream])).await;

            assert!(matches!(
                outcome,
                Err(DriverError::Config(ConfigError::OracleNetworkEncryption))
            ));
            let mut sent = Vec::new();
            client.read_to_end(&mut sent).await.unwrap();
            assert!(sent.is_empty(), "the client was let in");
        }
    }
}
