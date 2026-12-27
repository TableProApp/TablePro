use std::io;

use tablepro_core::NetworkEndpoint;
use tokio::io::{AsyncRead, AsyncReadExt};

pub(crate) const CONNECT: u8 = 1;
pub(crate) const ACCEPT: u8 = 2;
pub(crate) const REDIRECT: u8 = 5;
pub(crate) const DATA: u8 = 6;
pub(crate) const DATA_HEADER: usize = 10;
pub(crate) const RESEND: u8 = 11;
const MARKER: u8 = 12;
const MARKER_LENGTH: usize = 11;
const CONTROL: u8 = 14;
// The largest packet size Oracle can be set to.
const LONGEST_PACKET: usize = 2 * 1024 * 1024;

const HEADER: usize = 8;
const TYPE: usize = 4;
const FLAGS: usize = 5;
const TLS_RENEGOTIATION: u8 = 0x08;
// The first version whose packets carry a four-byte length, once the server has accepted it.
const WIDE_LENGTHS: u16 = 315;

const RESET: u8 = 2;

// Where a CONNECT and an ACCEPT say whether network encryption can be agreed on.
const CONNECT_SECURITY: usize = 32;
const ACCEPT_SECURITY: usize = 22;
const NEGOTIATION_WANTED: u8 = 0x01;
const NEGOTIATION_OFF: u8 = 0x04;
const NEGOTIATION_REQUIRED: u8 = 0x10;
const NO_SECURITY_SERVICES: u8 = 0x08;

const ACCEPT_PACKET_SIZE: usize = 32;
const NARROW_ACCEPT_PACKET_SIZE: usize = 12;
const ACCEPT_PROTOCOL_FLAGS: usize = 41;
// The login in one packet, which a server takes only in the clear.
const FAST_LOGIN: u8 = 0x10;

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

    // A CONNECT that lets the server ask for network encryption, which the client library turns off.
    pub(crate) fn open_to_negotiation(mut self) -> Self {
        if self.kind() == CONNECT
            && let Some(flags) = self.0.get_mut(CONNECT_SECURITY..CONNECT_SECURITY + 2)
        {
            for flag in flags {
                *flag = *flag & !NEGOTIATION_OFF | NEGOTIATION_WANTED;
            }
        }
        self
    }

    pub(crate) fn asks_for_negotiation(&self) -> bool {
        match self.0.get(ACCEPT_SECURITY..ACCEPT_SECURITY + 2) {
            Some(&[first, second]) => {
                first & NEGOTIATION_WANTED != 0 && first & NEGOTIATION_OFF == 0 && second & NO_SECURITY_SERVICES == 0
            }
            _ => false,
        }
    }

    // An ACCEPT as from a server the relay needn't negotiate with.
    pub(crate) fn negotiated(mut self) -> Self {
        if let Some(flags) = self.0.get_mut(ACCEPT_SECURITY) {
            *flags &= !NEGOTIATION_REQUIRED;
        }
        if let Some(flags) = self.0.get_mut(ACCEPT_PROTOCOL_FLAGS) {
            *flags &= !FAST_LOGIN;
        }
        self
    }

    // The longest packet the server takes.
    pub(crate) fn accepted_size(&self) -> Option<usize> {
        let size = match self.accepted_lengths() {
            Lengths::Wide => u32::from_be_bytes(*self.0.get(ACCEPT_PACKET_SIZE..)?.first_chunk()?),
            Lengths::Narrow => u16::from_be_bytes(*self.0.get(NARROW_ACCEPT_PACKET_SIZE..)?.first_chunk()?).into(),
        };
        usize::try_from(size).ok()
    }

    pub(crate) fn is_reset(&self) -> bool {
        self.kind() == MARKER && self.0.last() == Some(&RESET)
    }

    // A DATA packet's flags, which are always in the clear, and what follows them.
    pub(crate) fn data(&self) -> Option<([u8; 2], &[u8])> {
        let (flags, payload) = self.0.get(HEADER..)?.split_first_chunk()?;
        (self.kind() == DATA).then_some((*flags, payload))
    }

    // The packets a sealed connection sends in the clear. Any other type could be someone else's.
    pub(crate) fn goes_unsealed(&self) -> bool {
        match self.kind() {
            MARKER | CONTROL => true,
            _ => self.data().is_some_and(|(_, payload)| payload.is_empty()),
        }
    }

    // The address a REDIRECT's DATA packet names, and what follows it, which the client connects with.
    pub(crate) fn redirect_target(&self) -> Option<Redirect<'_>> {
        let payload = self.0.get(DATA_HEADER..)?;
        let split = payload.iter().position(|byte| *byte == 0)?;
        let address = std::str::from_utf8(&payload[..split]).ok()?;
        let port = descriptor_value(address, "PORT")?.parse().ok()?;
        let endpoint = NetworkEndpoint::new(descriptor_value(address, "HOST")?, port).ok()?;
        Some(Redirect {
            endpoint,
            over_tls: descriptor_value(address, "PROTOCOL")
                .is_some_and(|protocol| protocol.eq_ignore_ascii_case("TCPS")),
            connect_data: &payload[split..],
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Redirect<'a> {
    pub(crate) endpoint: NetworkEndpoint,
    pub(crate) over_tls: bool,
    pub(crate) connect_data: &'a [u8],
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

// A packet of the lengths an accepted connection uses.
pub(crate) fn data_packet(flags: [u8; 2], payload: &[u8], lengths: Lengths) -> io::Result<Vec<u8>> {
    let length = DATA_HEADER + payload.len();
    let mut bytes = Vec::with_capacity(length);
    match lengths {
        Lengths::Narrow => {
            bytes.extend_from_slice(&u16::try_from(length).map_err(io::Error::other)?.to_be_bytes());
            bytes.extend_from_slice(&[0; 2]);
        }
        Lengths::Wide => bytes.extend_from_slice(&u32::try_from(length).map_err(io::Error::other)?.to_be_bytes()),
    }
    bytes.extend_from_slice(&[DATA, 0, 0, 0]);
    bytes.extend_from_slice(&flags);
    bytes.extend_from_slice(payload);
    Ok(bytes)
}

// An interrupt marker, as the client library sends for its own call timeout.
pub(crate) fn break_packet(lengths: Lengths) -> [u8; 11] {
    match lengths {
        Lengths::Narrow => [0, 11, 0, 0, 12, 0, 0, 0, 1, 0, 3],
        Lengths::Wide => [0, 0, 0, 11, 12, 0, 0, 0, 1, 0, 3],
    }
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
        // The client library reads these bytes without looking whether they are there.
        let shortest = match header[TYPE] {
            DATA => DATA_HEADER,
            MARKER => MARKER_LENGTH,
            _ => HEADER,
        };
        match usize::try_from(length) {
            Ok(length) if (shortest..=LONGEST_PACKET).contains(&length) => Ok(Some(length)),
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
    async fn a_length_no_packet_has_is_refused() {
        for (lengths, header) in [
            (Lengths::Narrow, [0; 8]),
            (Lengths::Wide, [0, 0, 0, 9, DATA, 0, 0, 0]),
            (Lengths::Wide, [0, 0, 0, 10, MARKER, 0, 0, 0]),
            (Lengths::Wide, [0, 0x20, 0, 1, DATA, 0, 0, 0]),
        ] {
            let mut reader = PacketReader::new();
            reader.set_lengths(lengths);

            let error = reader.next(&mut header.as_slice()).await.unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{header:?}");
        }
    }

    #[test]
    fn a_redirect_names_its_address_and_keeps_the_connect_data() {
        let mut body = vec![0, 0];
        body.extend_from_slice(b"(ADDRESS=(PROTOCOL=TCP)(Host = node2.example.com)(PORT=1522))\0(DESCRIPTION=(X=1))");
        let sent = Packet(narrow(DATA, 0, &body));

        let Redirect {
            endpoint, connect_data, ..
        } = sent.redirect_target().unwrap();

        assert_eq!(endpoint, NetworkEndpoint::new("node2.example.com", 1522).unwrap());
        assert_eq!(connect_data, b"\0(DESCRIPTION=(X=1))");

        let [redirect, data] = redirect_to(4000, connect_data).unwrap();
        let length = u16::from_be_bytes([redirect.bytes()[8], redirect.bytes()[9]]);
        assert_eq!(redirect.kind(), REDIRECT);
        assert_eq!(usize::from(length), data.bytes().len() - 10);
        let Redirect {
            endpoint, connect_data, ..
        } = data.redirect_target().unwrap();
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
