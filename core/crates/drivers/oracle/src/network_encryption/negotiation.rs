//! The packets that agree on Oracle's native network encryption: one with
//! what each side offers, and the client's half of a key exchange.

use tablepro_core::OracleEncryption;

use super::checksum::ChecksumKind;
use super::cipher::CipherKind;

const MAGIC: u32 = 0xDEAD_BEEF;
const VERSION: u32 = 0x0B20_0200;
const HEADER: usize = 13;

const AUTHENTICATION: u16 = 1;
const ENCRYPTION: u16 = 2;
const INTEGRITY: u16 = 3;
const SUPERVISOR: u16 = 4;

const BYTES: u16 = 1;
const UB1: u16 = 2;
const UB2: u16 = 3;
const VERSION_FIELD: u16 = 5;
const STATUS: u16 = 6;

const NO_ALGORITHM: u8 = 0;
const CLIENT_ID: [u8; 8] = [0, 0, 16, 28, 102, 236, 40, 234];
const PASSWORD_LOGIN: u16 = 0xFCFF;
const FIELDS_WITH_KEY_EXCHANGE: u16 = 8;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Answer {
    pub(super) cipher: Option<CipherKind>,
    pub(super) checksum: Option<ChecksumKind>,
    pub(super) exchange: Option<KeyExchange>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct KeyExchange {
    pub(super) generator: Vec<u8>,
    pub(super) prime: Vec<u8>,
    pub(super) server_key: Vec<u8>,
    pub(super) iv: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    // The number of the ORA error the server gave.
    Server(u32),
    Malformed(&'static str),
}

// The server takes the client's level from where "none" sits in its lists.
fn offer(algorithms: impl Iterator<Item = u8>, level: OracleEncryption) -> Vec<u8> {
    let none = std::iter::once(NO_ALGORITHM);
    match level {
        OracleEncryption::Rejected => none.collect(),
        OracleEncryption::Accepted => none.chain(algorithms).collect(),
        OracleEncryption::Requested => algorithms.chain(none).collect(),
        OracleEncryption::Required => algorithms.collect(),
    }
}

pub(super) fn request(level: OracleEncryption) -> Vec<u8> {
    let version = VERSION.to_be_bytes();
    let mut services = Vec::new();
    for service in [SUPERVISOR, AUTHENTICATION, ENCRYPTION, INTEGRITY] {
        services.extend_from_slice(&service.to_be_bytes());
    }
    let mut supervised = MAGIC.to_be_bytes().to_vec();
    supervised.extend_from_slice(&[0, 3, 0, 0, 0, 4]);
    supervised.extend_from_slice(&services);

    let ciphers = offer(CipherKind::ALL.iter().map(|kind| kind.id()), level);
    let checksums = offer(ChecksumKind::ALL.iter().map(|kind| kind.id()), level);
    message(&[
        service(
            SUPERVISOR,
            &[(VERSION_FIELD, &version), (BYTES, &CLIENT_ID), (BYTES, &supervised)],
        ),
        service(
            AUTHENTICATION,
            &[
                (VERSION_FIELD, &version),
                (UB2, &[0xE0, 0xE1]),
                (STATUS, &PASSWORD_LOGIN.to_be_bytes()),
            ],
        ),
        service(ENCRYPTION, &[(VERSION_FIELD, &version), (BYTES, &ciphers), (UB1, &[1])]),
        service(INTEGRITY, &[(VERSION_FIELD, &version), (BYTES, &checksums)]),
    ])
}

pub(super) fn client_key(key: &[u8]) -> Vec<u8> {
    message(&[service(INTEGRITY, &[(BYTES, key)])])
}

fn message(services: &[Vec<u8>]) -> Vec<u8> {
    let length = HEADER + services.iter().map(Vec::len).sum::<usize>();
    let mut bytes = MAGIC.to_be_bytes().to_vec();
    bytes.extend_from_slice(&wire_length(length));
    bytes.extend_from_slice(&VERSION.to_be_bytes());
    bytes.extend_from_slice(&wire_length(services.len()));
    bytes.push(0);
    bytes.extend(services.iter().flatten());
    bytes
}

fn service(kind: u16, fields: &[(u16, &[u8])]) -> Vec<u8> {
    let mut bytes = kind.to_be_bytes().to_vec();
    bytes.extend_from_slice(&wire_length(fields.len()));
    bytes.extend_from_slice(&[0; 4]);
    for (kind, value) in fields {
        bytes.extend_from_slice(&wire_length(value.len()));
        bytes.extend_from_slice(&kind.to_be_bytes());
        bytes.extend_from_slice(value);
    }
    bytes
}

// Everything sent here is a list of a few bytes, or a key no longer than the prime `KeyExchange` was checked for.
fn wire_length(length: usize) -> [u8; 2] {
    u16::try_from(length).unwrap_or(u16::MAX).to_be_bytes()
}

// Another header counts as whole, so that reading it says what is wrong.
pub(super) fn is_whole(bytes: &[u8]) -> bool {
    let mut fields = Fields(bytes);
    match (fields.u32(), fields.u16()) {
        (Ok(MAGIC), Ok(length)) => bytes.len() >= usize::from(length),
        (Ok(MAGIC) | Err(_), _) => false,
        _ => true,
    }
}

pub(super) fn read_answer(bytes: &[u8]) -> Result<Answer, Refusal> {
    let mut fields = Fields(bytes);
    if fields.u32()? != MAGIC {
        return Err(Refusal::Malformed("its answer has another header"));
    }
    fields.take(6)?;
    let services = fields.u16()?;
    fields.take(1)?;

    let mut answer = Answer {
        cipher: None,
        checksum: None,
        exchange: None,
    };
    for _ in 0..services {
        let (kind, count, error) = (fields.u16()?, fields.u16()?, fields.u32()?);
        if error != 0 {
            return Err(Refusal::Server(error));
        }
        let mut values = Vec::new();
        for _ in 0..count {
            values.push(fields.field()?);
        }
        match kind {
            ENCRYPTION => {
                answer.cipher = match chosen(&values)? {
                    NO_ALGORITHM => None,
                    id => Some(CipherKind::with_id(id).ok_or(Refusal::Malformed("it chose a cipher nobody offered"))?),
                };
            }
            INTEGRITY => {
                answer.checksum = match chosen(&values)? {
                    NO_ALGORITHM => None,
                    id => Some(
                        ChecksumKind::with_id(id).ok_or(Refusal::Malformed("it chose a checksum nobody offered"))?,
                    ),
                };
                if count == FIELDS_WITH_KEY_EXCHANGE {
                    answer.exchange = Some(key_exchange(&values)?);
                }
            }
            SUPERVISOR | AUTHENTICATION => {}
            _ => return Err(Refusal::Malformed("its answer names an unknown service")),
        }
    }
    Ok(answer)
}

fn chosen(values: &[(u16, &[u8])]) -> Result<u8, Refusal> {
    match values {
        [(VERSION_FIELD, _), (UB1, [id]), ..] => Ok(*id),
        _ => Err(Refusal::Malformed("its answer chooses nothing")),
    }
}

fn key_exchange(values: &[(u16, &[u8])]) -> Result<KeyExchange, Refusal> {
    let [
        _,
        _,
        (UB2, _),
        (UB2, _),
        (BYTES, generator),
        (BYTES, prime),
        (BYTES, server_key),
        (BYTES, iv),
    ] = values
    else {
        return Err(Refusal::Malformed("its key exchange is incomplete"));
    };
    Ok(KeyExchange {
        generator: generator.to_vec(),
        prime: prime.to_vec(),
        server_key: server_key.to_vec(),
        iv: iv.to_vec(),
    })
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], Refusal> {
        let (taken, rest) = self
            .0
            .split_at_checked(length)
            .ok_or(Refusal::Malformed("its answer is cut short"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn u16(&mut self) -> Result<u16, Refusal> {
        self.take(2)
            .map(|bytes| bytes.iter().fold(0, |value, byte| value << 8 | u16::from(*byte)))
    }

    fn u32(&mut self) -> Result<u32, Refusal> {
        self.take(4)
            .map(|bytes| bytes.iter().fold(0, |value, byte| value << 8 | u32::from(*byte)))
    }

    fn field(&mut self) -> Result<(u16, &'a [u8]), Refusal> {
        let (length, kind) = (self.u16()?, self.u16()?);
        if kind > STATUS {
            return Err(Refusal::Malformed("its answer has a field of an unknown type"));
        }
        Ok((kind, self.take(usize::from(length))?))
    }
}

#[cfg(test)]
#[path = "negotiation_tests.rs"]
pub(super) mod tests;
