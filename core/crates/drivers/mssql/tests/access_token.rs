#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::{
    ConfigError, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    DriverError, LivenessPolicy, NetworkEndpoint, NetworkTarget, TlsConfig, TlsMode, WorkspaceSettings,
};
use tablepro_driver_mssql::MssqlDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::{PkiFile, TestPki};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::{DEFAULT_VERSIONS, ServerConfig, crypto};
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.eyJhdWQiOiJkYiJ9.c2lnbmF0dXJl";
const REFUSED: &str = "Login failed for user '<token-identified principal>'.";
const PRELOGIN: u8 = 0x12;
const LOGIN7: u8 = 0x10;
const RESPONSE: u8 = 0x04;

struct Received {
    prelogin: Vec<u8>,
    login: Vec<u8>,
}

async fn read_message(stream: &mut (impl AsyncRead + Unpin)) -> std::io::Result<(u8, Vec<u8>)> {
    let mut message = Vec::new();
    loop {
        let mut header = [0u8; 8];
        stream.read_exact(&mut header).await?;
        let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let mut body = vec![0u8; length - header.len()];
        stream.read_exact(&mut body).await?;
        message.extend(body);
        if header[1] & 0x01 != 0 {
            return Ok((header[0], message));
        }
    }
}

async fn respond(stream: &mut (impl AsyncWrite + Unpin), body: &[u8]) -> std::io::Result<()> {
    let length = u16::try_from(body.len() + 8).unwrap().to_be_bytes();
    let mut packet = vec![RESPONSE, 0x01, length[0], length[1], 0, 0, 1, 0];
    packet.extend(body);
    stream.write_all(&packet).await?;
    stream.flush().await
}

// VERSION, ENCRYPTION and FEDAUTHREQUIRED (MS-TDS 2.2.6.5).
const PRELOGIN_ANSWER: [u8; 24] = [
    0x00, 0x00, 0x10, 0x00, 0x06, 0x01, 0x00, 0x16, 0x00, 0x01, 0x06, 0x00, 0x17, 0x00, 0x01, 0xff, 0x10, 0x00, 0x03,
    0xe8, 0x00, 0x00, 0x00, 0x01,
];

fn login_refusal() -> Vec<u8> {
    let text: Vec<u8> = REFUSED.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut error = 18456u32.to_le_bytes().to_vec();
    error.extend([1, 14]);
    error.extend(u16::try_from(REFUSED.len()).unwrap().to_le_bytes());
    error.extend(text);
    // No server or procedure name, line 1.
    error.extend([0, 0, 1, 0, 0, 0]);
    let mut body = vec![0xaa];
    body.extend(u16::try_from(error.len()).unwrap().to_le_bytes());
    body.extend(error);
    // DONE with an error.
    body.extend([0xfd, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    body
}

// A server that takes strict TLS, reads one login and refuses it.
async fn serve_one_login(listener: TcpListener, tls: TlsAcceptor) -> std::io::Result<Received> {
    let (socket, _) = listener.accept().await?;
    let mut stream = tls.accept(socket).await?;
    let (kind, prelogin) = read_message(&mut stream).await?;
    assert_eq!(kind, PRELOGIN);
    respond(&mut stream, &PRELOGIN_ANSWER).await?;
    let (kind, login) = read_message(&mut stream).await?;
    assert_eq!(kind, LOGIN7);
    respond(&mut stream, &login_refusal()).await?;
    Ok(Received { prelogin, login })
}

fn acceptor(pki: &TestPki) -> TlsAcceptor {
    let chain = CertificateDer::pem_file_iter(pki.path(PkiFile::ServerCertificate))
        .and_then(Iterator::collect)
        .unwrap();
    let key = PrivateKeyDer::from_pem_file(pki.path(PkiFile::ServerKey)).unwrap();
    let mut config = ServerConfig::builder_with_provider(Arc::new(crypto::aws_lc_rs::default_provider()))
        .with_protocol_versions(DEFAULT_VERSIONS)
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
    config.alpn_protocols = vec![b"tds/8.0".to_vec()];
    TlsAcceptor::from(Arc::new(config))
}

async fn connect(port: u16, token: &str, tls: TlsConfig) -> Result<Arc<dyn Connection>, DriverError> {
    let service = NetworkEndpoint::new("127.0.0.1", port).unwrap();
    let options = ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: Arc::new(DirectTcpTransport::new(service, &LivenessPolicy::DESKTOP)),
            credentials: Credentials::AccessToken(SecretString::from(token)),
            database: None,
            tls,
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness: LivenessPolicy::DESKTOP,
        environment: ConnectEnvironment::new("test"),
    };
    MssqlDriver.connect(options, CancellationToken::new()).await
}

// The byte count of a LOGIN7 field, from its entry in the offset table.
fn field_length(login: &[u8], entry: usize) -> u16 {
    u16::from_le_bytes([login[entry + 2], login[entry + 3]])
}

fn feature_extension(login: &[u8]) -> &[u8] {
    let pointer = usize::from(u16::from_le_bytes([login[56], login[57]]));
    let data = u32::from_le_bytes(login[pointer..pointer + 4].try_into().unwrap());
    &login[usize::try_from(data).unwrap()..]
}

// A pre-login option's value.
fn prelogin_option(message: &[u8], wanted: u8) -> Option<&[u8]> {
    message
        .as_chunks::<5>()
        .0
        .iter()
        .take_while(|option| option[0] != 0xff)
        .find(|option| option[0] == wanted)
        .map(|option| {
            let offset = usize::from(u16::from_be_bytes([option[1], option[2]]));
            let length = usize::from(u16::from_be_bytes([option[3], option[4]]));
            &message[offset..offset + length]
        })
}

#[tokio::test]
async fn the_token_signs_in_alone_and_a_refusal_is_about_the_token() {
    let pki = TestPki::generate().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(serve_one_login(listener, acceptor(&pki)));
    let tls = TlsConfig {
        mode: TlsMode::Strict,
        ca_file: Some(pki.path(PkiFile::Ca)),
        server_name: Some("localhost".to_owned()),
        ..TlsConfig::verify_full()
    };

    let refused = connect(port, &format!("  {TOKEN}\n"), tls).await.err().unwrap();
    let received = server.await.unwrap().unwrap();

    assert_eq!(prelogin_option(&received.prelogin, 0x06), Some([1].as_slice()));
    let login = &received.login;
    assert_eq!(field_length(login, 40), 0, "a user name was sent");
    assert_eq!(field_length(login, 44), 0, "a password was sent");
    assert_ne!(login[27] & 0x10, 0, "the login announced no feature extension");
    let token: Vec<u8> = TOKEN.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let token_length = u32::try_from(token.len()).unwrap();
    // FEDAUTH, a security token, with the server's own answer to FEDAUTHREQUIRED echoed.
    let mut expected = vec![0x02];
    expected.extend((token_length + 5).to_le_bytes());
    expected.push(0x03);
    expected.extend(token_length.to_le_bytes());
    expected.extend(token);
    expected.push(0xff);
    assert_eq!(feature_extension(login), expected);

    let DriverError::AccessTokenRefused {
        diagnostics: Some(diagnostics),
    } = &refused
    else {
        panic!("expected a refused token, got {refused:?}");
    };
    assert_eq!(diagnostics.message, REFUSED);
    assert!(!format!("{refused:?} {refused}").contains(TOKEN));
}

#[tokio::test]
async fn a_token_that_cannot_be_sent_safely_is_refused_before_dialing() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cases = [
        (TOKEN, TlsConfig::disabled(), ConfigError::AccessTokenNeedsTls),
        ("", TlsConfig::verify_full(), ConfigError::AccessTokenMissing),
        ("eyJ0 eyJh", TlsConfig::verify_full(), ConfigError::AccessTokenInvalid),
    ];
    for (token, tls, expected) in cases {
        let refused = connect(port, token, tls).await.err().unwrap();

        assert!(
            matches!(&refused, DriverError::Config(problem) if *problem == expected),
            "{refused:?}"
        );
    }
    let dialed = tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept()).await;
    assert!(dialed.is_err(), "the server was dialed");
}
