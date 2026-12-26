use std::io;

use tablepro_core::NetworkEndpoint;
use tokio::io::{AsyncRead, AsyncReadExt};

#[cfg(test)]
pub(crate) const CONNECT: u8 = 1;
pub(crate) const ACCEPT: u8 = 2;
pub(crate) const REDIRECT: u8 = 5;
pub(crate) const DATA: u8 = 6;
pub(crate) const RESEND: u8 = 11;

const HEADER: usize = 8;
const DATA_HEADER: usize = 10;
const TYPE: usize = 4;
const FLAGS: usize = 5;
const TLS_RENEGOTIATION: u8 = 0x08;
// The first version whose packets carry a four-byte length, once the server has accepted it.
const WIDE_LENGTHS: u16 = 315;

// An interrupt marker, as the client library sends for its own call timeout.
pub(crate) const BREAK: [u8; 11] = [0, 0, 0, 11, 12, 0, 0, 0, 1, 0, 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lengths {
    Narrow,
    Wide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Packet(Vec<u8>);

impl Packet {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn kind(&self) -> u8 {
        self.0[TYPE]
    }

    pub(crate) fn asks_for_tls_again(&self) -> bool {
        self.kind() == RESEND && self.0[FLAGS] & TLS_RENEGOTIATION != 0
    }

    pub(crate) fn without_tls_request(mut self) -> Self {
        self.0[FLAGS] &= !TLS_RENEGOTIATION;
        self
    }

    pub(crate) fn accepted_lengths(&self) -> Lengths {
        match self.0.get(HEADER..HEADER + 2) {
            Some(version) if u16::from_be_bytes([version[0], version[1]]) >= WIDE_LENGTHS => Lengths::Wide,
            _ => Lengths::Narrow,
        }
    }

    // The address a REDIRECT's DATA packet names, and what follows it, which the client connects with.
    pub(crate) fn redirect_target(&self) -> Option<(NetworkEndpoint, &[u8])> {
        let payload = self.0.get(DATA_HEADER..)?;
        let split = payload.iter().position(|byte| *byte == 0)?;
        let address = std::str::from_utf8(&payload[..split]).ok()?;
        let port = descriptor_value(address, "PORT")?.parse().ok()?;
        let endpoint = NetworkEndpoint::new(descriptor_value(address, "HOST")?, port).ok()?;
        Some((endpoint, &payload[split..]))
    }
}

// The REDIRECT and DATA packets that send the client to `port` on this machine.
pub(crate) fn redirect_to(port: u16, connect_data: &[u8]) -> io::Result<[Packet; 2]> {
    let mut payload = format!("(ADDRESS=(PROTOCOL=tcp)(HOST=127.0.0.1)(PORT={port}))").into_bytes();
    payload.extend_from_slice(connect_data);
    let length = u16::try_from(payload.len()).map_err(io::Error::other)?;
    let mut data = vec![0, 0];
    data.extend_from_slice(&payload);
    Ok([packet(REDIRECT, &length.to_be_bytes())?, packet(DATA, &data)?])
}

fn packet(kind: u8, body: &[u8]) -> io::Result<Packet> {
    let length = u16::try_from(HEADER + body.len()).map_err(io::Error::other)?;
    let mut bytes = length.to_be_bytes().to_vec();
    bytes.extend_from_slice(&[0, 0, kind, 0, 0, 0]);
    bytes.extend_from_slice(body);
    Ok(Packet(bytes))
}

fn descriptor_value<'a>(address: &'a str, key: &str) -> Option<&'a str> {
    address.split('(').find_map(|part| {
        let (name, value) = part.split_once('=')?;
        let value = value.split(')').next()?.trim();
        (name.trim().eq_ignore_ascii_case(key) && !value.is_empty()).then_some(value)
    })
}

#[derive(Debug)]
pub(crate) struct PacketReader {
    buffer: Vec<u8>,
    lengths: Lengths,
}

impl PacketReader {
    pub(crate) fn new() -> Self {
        Self {
            buffer: Vec::new(),
            lengths: Lengths::Narrow,
        }
    }

    pub(crate) fn set_lengths(&mut self, lengths: Lengths) {
        self.lengths = lengths;
    }

    // What was read past the last whole packet.
    pub(crate) fn take_rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.buffer)
    }

    // Cancel safe: what was read stays in the buffer. None once the stream ends.
    pub(crate) async fn next<R: AsyncRead + Unpin>(&mut self, stream: &mut R) -> io::Result<Option<Packet>> {
        loop {
            if let Some(length) = self.next_length()?
                && self.buffer.len() >= length
            {
                let rest = self.buffer.split_off(length);
                return Ok(Some(Packet(std::mem::replace(&mut self.buffer, rest))));
            }
            if stream.read_buf(&mut self.buffer).await? == 0 {
                return Ok(None);
            }
        }
    }

    fn next_length(&self) -> io::Result<Option<usize>> {
        let Some(header) = self.buffer.get(..HEADER) else {
            return Ok(None);
        };
        let length = match self.lengths {
            Lengths::Narrow => u32::from(u16::from_be_bytes([header[0], header[1]])),
            Lengths::Wide => u32::from_be_bytes([header[0], header[1], header[2], header[3]]),
        };
        match usize::try_from(length) {
            Ok(length) if length >= HEADER => Ok(Some(length)),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a TNS packet gave its length as {length}"),
            )),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn narrow(kind: u8, flags: u8, body: &[u8]) -> Vec<u8> {
        let mut bytes = packet(kind, body).unwrap().0;
        bytes[FLAGS] = flags;
        bytes
    }

    pub(crate) fn wide(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut bytes = u32::try_from(HEADER + body.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(&[kind, 0, 0, 0]);
        bytes.extend_from_slice(body);
        bytes
    }

    #[tokio::test]
    async fn packets_are_cut_at_their_lengths_however_the_bytes_arrive() {
        let mut sent = narrow(CONNECT, 0, b"first");
        sent.extend(narrow(DATA, 0, b"second"));
        let mut stream = tokio_test_stream(sent.chunks(3).map(<[u8]>::to_vec).collect());
        let mut reader = PacketReader::new();

        let first = reader.next(&mut stream).await.unwrap().unwrap();
        let second = reader.next(&mut stream).await.unwrap().unwrap();

        assert_eq!((first.kind(), &first.bytes()[8..]), (CONNECT, &b"first"[..]));
        assert_eq!((second.kind(), &second.bytes()[8..]), (DATA, &b"second"[..]));
        assert_eq!(reader.next(&mut stream).await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_accepted_version_decides_the_width_of_later_lengths() {
        let accept = |version: u16| Packet(narrow(ACCEPT, 0, &version.to_be_bytes()));
        assert_eq!(accept(314).accepted_lengths(), Lengths::Narrow);
        assert_eq!(accept(319).accepted_lengths(), Lengths::Wide);

        let body = vec![7; 70_000];
        let sent = wide(DATA, &body);
        let mut reader = PacketReader::new();
        reader.set_lengths(Lengths::Wide);

        let read = reader.next(&mut sent.as_slice()).await.unwrap().unwrap();

        assert_eq!(read.bytes().len(), 70_008);
    }

    #[tokio::test]
    async fn a_length_shorter_than_its_own_header_is_refused() {
        let mut reader = PacketReader::new();

        let error = reader.next(&mut [0_u8; 8].as_slice()).await.unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_redirect_names_its_address_and_keeps_the_connect_data() {
        let mut body = vec![0, 0];
        body.extend_from_slice(b"(ADDRESS=(PROTOCOL=TCP)(Host = node2.example.com)(PORT=1522))\0(DESCRIPTION=(X=1))");
        let sent = Packet(narrow(DATA, 0, &body));

        let (endpoint, connect_data) = sent.redirect_target().unwrap();

        assert_eq!(endpoint, NetworkEndpoint::new("node2.example.com", 1522).unwrap());
        assert_eq!(connect_data, b"\0(DESCRIPTION=(X=1))");

        let [redirect, data] = redirect_to(4000, connect_data).unwrap();
        let length = u16::from_be_bytes([redirect.bytes()[8], redirect.bytes()[9]]);
        assert_eq!(redirect.kind(), REDIRECT);
        assert_eq!(usize::from(length), data.bytes().len() - 10);
        let (endpoint, connect_data) = data.redirect_target().unwrap();
        assert_eq!(endpoint, NetworkEndpoint::new("127.0.0.1", 4000).unwrap());
        assert_eq!(connect_data, b"\0(DESCRIPTION=(X=1))");
    }

    #[test]
    fn a_redirect_without_an_address_names_nothing() {
        for body in [
            &b"\0\0"[..],
            b"\0\0(ADDRESS=(PORT=1521))\0x",
            b"\0\0(HOST=a)(PORT=1521)",
        ] {
            assert_eq!(Packet(narrow(DATA, 0, body)).redirect_target(), None);
        }
    }

    #[test]
    fn only_a_resend_with_its_flag_asks_for_tls_again() {
        let asked = Packet(narrow(RESEND, TLS_RENEGOTIATION, b""));
        assert!(asked.asks_for_tls_again());
        assert!(!asked.without_tls_request().asks_for_tls_again());
        assert!(!Packet(narrow(RESEND, 0, b"")).asks_for_tls_again());
        assert!(!Packet(narrow(DATA, TLS_RENEGOTIATION, b"")).asks_for_tls_again());
    }

    fn tokio_test_stream(chunks: Vec<Vec<u8>>) -> tokio::io::DuplexStream {
        let (mut writer, reader) = tokio::io::duplex(4);
        tokio::spawn(async move {
            for chunk in chunks {
                tokio::io::AsyncWriteExt::write_all(&mut writer, &chunk).await.unwrap();
            }
        });
        reader
    }
}
