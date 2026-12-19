// TLS for the fork's TlsConnector hook, on Secure Transport: the only TLS stack Apple ships
// that runs over a socket the caller already owns.
#![allow(deprecated)]

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, TCFType};
use dameng::{TlsConnector, TlsFailure, TlsMode, Transport};
use security_framework::certificate::SecCertificate;
use security_framework::identity::SecIdentity;
use security_framework::policy::SecPolicy;
use security_framework::secure_transport::{
    HandshakeError, MidHandshakeSslStream, SslConnectionType, SslContext, SslProtocol, SslProtocolSide, SslStream,
};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, TcpStream};
use std::time::Duration;

pub struct SecureTransport {
    mode: TlsMode,
    // Checked and sent as SNI in place of the dialed host, which is a loopback address behind a tunnel.
    server_name: Option<String>,
    anchors: Vec<SecCertificate>,
    identity: Option<SecIdentity>,
    chain: Vec<SecCertificate>,
}

pub unsafe fn certificates(array: CFArrayRef, field: &str) -> Result<Vec<SecCertificate>, String> {
    if array.is_null() {
        return Ok(Vec::new());
    }
    let array = CFArray::<CFType>::wrap_under_get_rule(array);
    array
        .iter()
        .map(|item| {
            item.downcast::<SecCertificate>()
                .ok_or_else(|| format!("{field} holds something other than a certificate"))
        })
        .collect()
}

impl SecureTransport {
    pub fn new(
        mode: TlsMode,
        server_name: Option<String>,
        anchors: Vec<SecCertificate>,
        identity: Option<SecIdentity>,
        chain: Vec<SecCertificate>,
    ) -> Self {
        SecureTransport {
            mode,
            server_name,
            anchors,
            identity,
            chain,
        }
    }

    fn handshake<S: Read + Write>(&self, stream: S, host: &str) -> Result<SslStream<S>, TlsFailure> {
        let host = self.server_name.as_deref().unwrap_or(host);
        let failure = |error: security_framework::base::Error| TlsFailure::Handshake(error.to_string());
        let mut context = SslContext::new(SslProtocolSide::CLIENT, SslConnectionType::STREAM).map_err(failure)?;
        // SNI carries a name, never an address.
        if host.parse::<IpAddr>().is_err() {
            context.set_peer_domain_name(host).map_err(failure)?;
        }
        if let Some(identity) = &self.identity {
            context.set_certificate(identity, &self.chain).map_err(failure)?;
        }
        context.set_protocol_version_min(SslProtocol::TLS12).map_err(failure)?;
        context.set_break_on_server_auth(true).map_err(failure)?;
        let mut pending = match context.handshake(stream) {
            Ok(stream) => return Ok(stream),
            Err(HandshakeError::Interrupted(pending)) => pending,
            Err(HandshakeError::Failure(error)) => return Err(failure(error)),
        };
        loop {
            if pending.would_block() {
                // The read timeout is what is left of the connect timeout.
                return Err(TlsFailure::Handshake(
                    "the server did not finish the handshake within the connect timeout".into(),
                ));
            }
            if !pending.server_auth_completed() {
                return Err(TlsFailure::Handshake(pending.error().to_string()));
            }
            self.check_peer(&pending, host)?;
            pending = match pending.handshake() {
                Ok(stream) => return Ok(stream),
                Err(HandshakeError::Interrupted(next)) => next,
                Err(HandshakeError::Failure(error)) => return Err(failure(error)),
            };
        }
    }

    fn check_peer<S>(&self, pending: &MidHandshakeSslStream<S>, host: &str) -> Result<(), TlsFailure> {
        let hostname = match self.mode {
            TlsMode::VerifyIdentity => Some(host),
            TlsMode::VerifyCa => None,
            _ => return Ok(()),
        };
        let certificate = |reason: String| TlsFailure::Certificate(reason);
        let mut trust = pending
            .context()
            .peer_trust2()
            .map_err(|error| certificate(error.to_string()))?
            .ok_or_else(|| certificate("the server sent no certificate".into()))?;
        trust
            .set_policy(&SecPolicy::create_ssl(SslProtocolSide::SERVER, hostname))
            .map_err(|error| certificate(error.to_string()))?;
        if !self.anchors.is_empty() {
            trust
                .set_anchor_certificates(&self.anchors)
                .map_err(|error| certificate(error.to_string()))?;
            trust
                .set_trust_anchor_certificates_only(true)
                .map_err(|error| certificate(error.to_string()))?;
        }
        trust
            .evaluate_with_error()
            .map_err(|error| certificate(error.description().to_string()))
    }
}

struct Tls(SslStream<TcpStream>);

impl Read for Tls {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for Tls {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Transport for Tls {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.get_ref().set_read_timeout(timeout)
    }

    fn shutdown(&self) {
        let _ = self.0.get_ref().shutdown(Shutdown::Both);
    }
}

impl TlsConnector for SecureTransport {
    fn wrap(&self, stream: TcpStream, host: &str) -> Result<Box<dyn Transport>, TlsFailure> {
        Ok(Box::new(Tls(self.handshake(stream, host)?)))
    }

    fn handshake_only(&self, stream: &TcpStream, host: &str) -> Result<(), TlsFailure> {
        // Dropping the session frees it without a close_notify: the server goes on in plaintext.
        self.handshake(stream, host).map(drop)
    }
}
