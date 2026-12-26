//! Oracle's native network encryption, which a server can ask for in place
//! of TLS. The client library refuses it, so the relay speaks it.

mod checksum;
mod cipher;
mod negotiation;
mod rc4;

use aws_lc_rs::rand;
use num_bigint::BigUint;
use tablepro_core::{ConfigError, DriverError, OracleEncryption, ServerCode, ServerDiagnostics};

use self::checksum::{Checksum, Sender};
use self::cipher::{BLOCK, Decryptor, Encryptor};
use self::negotiation::{Answer, KeyExchange, Refusal};

const TRAILER: usize = 1;
// 4096 bits. Servers send up to 2048, and the work grows with the cube of it.
const LONGEST_PRIME: usize = 512;

// What the client sends the server, and what is agreed once it has.
pub(crate) struct Agreement {
    pub(crate) client_key: Option<Vec<u8>>,
    pub(crate) protection: Option<(Seal, Unseal)>,
}

pub(crate) fn request(level: OracleEncryption) -> Vec<u8> {
    negotiation::request(level)
}

pub(crate) fn is_whole(answer: &[u8]) -> bool {
    negotiation::is_whole(answer)
}

pub(crate) fn agree(answer: &[u8], level: OracleEncryption) -> Result<Agreement, DriverError> {
    let answer = negotiation::read_answer(answer).map_err(refused)?;
    if level == OracleEncryption::Required && (answer.cipher.is_none() || answer.checksum.is_none()) {
        return Err(ConfigError::OracleNetworkEncryption.into());
    }
    if answer.cipher.is_none() && answer.checksum.is_none() {
        return Ok(Agreement {
            client_key: None,
            protection: None,
        });
    }
    let exchange = answer
        .exchange
        .as_ref()
        .ok_or_else(|| protocol("the server chose an algorithm and sent no key"))?;
    let mut private = vec![0; exchange.prime.len()];
    rand::fill(&mut private).map_err(|_| protocol("no random numbers for a key"))?;
    let (public, secret) = exchange
        .keys(&private)
        .ok_or_else(|| protocol("the server's key is unusable"))?;
    let protection =
        protection(&answer, &secret, &exchange.iv).ok_or_else(|| protocol("the agreed key is too short"))?;
    Ok(Agreement {
        client_key: Some(negotiation::client_key(&public)),
        protection: Some(protection),
    })
}

fn protection(answer: &Answer, secret: &[u8], iv: &[u8]) -> Option<(Seal, Unseal)> {
    let checksum = |sender| match answer.checksum {
        Some(kind) => Checksum::new(kind, secret, iv, sender).map(Some),
        None => Some(None),
    };
    let seal = Seal {
        cipher: match answer.cipher {
            Some(kind) => Some(Encryptor::new(kind, secret)?),
            None => None,
        },
        checksum: checksum(Sender::Client)?,
    };
    let unseal = Unseal {
        cipher: match answer.cipher {
            Some(kind) => Some(Decryptor::new(kind, secret)?),
            None => None,
        },
        checksum: checksum(Sender::Server)?,
    };
    Some((seal, unseal))
}

impl KeyExchange {
    // The client's public key and the shared secret, each as long as the prime.
    fn keys(&self, private: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        let length = self.prime.len();
        let prime = BigUint::from_bytes_be(&self.prime);
        let server_key = BigUint::from_bytes_be(&self.server_key);
        let one = BigUint::from(1_u8);
        // A key of 0, 1 or the prime less one gives a secret anyone can name.
        if length > LONGEST_PRIME || server_key <= one || &server_key + &one >= prime {
            return None;
        }
        let private = BigUint::from_bytes_be(private);
        let padded = |number: BigUint| {
            let digits = number.to_bytes_be();
            let mut bytes = vec![0; length.checked_sub(digits.len())?];
            bytes.extend_from_slice(&digits);
            Some(bytes)
        };
        let public = BigUint::from_bytes_be(&self.generator).modpow(&private, &prime);
        Some((padded(public)?, padded(server_key.modpow(&private, &prime))?))
    }
}

// Protects what the client sends.
pub(crate) struct Seal {
    cipher: Option<Encryptor>,
    checksum: Option<Checksum>,
}

impl Seal {
    // How much can be sealed into `room` bytes.
    pub(crate) fn capacity(&self, room: usize) -> usize {
        let room = room.saturating_sub(TRAILER);
        let room = match self.cipher {
            Some(_) => room.saturating_sub(TRAILER) / BLOCK * BLOCK,
            None => room,
        };
        room.saturating_sub(self.checksum.as_ref().map_or(0, Checksum::len))
    }

    pub(crate) fn seal(&mut self, payload: &[u8]) -> Result<Vec<u8>, DriverError> {
        let mut data = payload.to_vec();
        self.apply(&mut data)
            .ok_or_else(|| protocol("a packet could not be encrypted"))?;
        Ok(data)
    }

    fn apply(&mut self, data: &mut Vec<u8>) -> Option<()> {
        if let Some(checksum) = &mut self.checksum {
            checksum.append(data)?;
        }
        if let Some(cipher) = &self.cipher {
            cipher.encrypt(data)?;
        }
        data.push(0);
        Some(())
    }

    pub(crate) fn restart(&mut self) -> Result<(), DriverError> {
        restart(self.checksum.as_mut())
    }
}

// Opens what the server sends.
pub(crate) struct Unseal {
    cipher: Option<Decryptor>,
    checksum: Option<Checksum>,
}

impl Unseal {
    pub(crate) fn unseal(&mut self, payload: &[u8]) -> Result<Vec<u8>, DriverError> {
        let mut data = payload.to_vec();
        self.apply(&mut data)
            .ok_or_else(|| protocol("a packet from the server failed its check"))?;
        Ok(data)
    }

    fn apply(&mut self, data: &mut Vec<u8>) -> Option<()> {
        data.pop()?;
        if let Some(cipher) = &self.cipher {
            cipher.decrypt(data)?;
        }
        if let Some(checksum) = &mut self.checksum {
            checksum.strip(data)?;
        }
        Some(())
    }

    pub(crate) fn restart(&mut self) -> Result<(), DriverError> {
        restart(self.checksum.as_mut())
    }
}

fn restart(checksum: Option<&mut Checksum>) -> Result<(), DriverError> {
    match checksum {
        Some(checksum) => checksum
            .restart()
            .ok_or_else(|| protocol("the checksums could not start again")),
        None => Ok(()),
    }
}

fn refused(refusal: Refusal) -> DriverError {
    match refusal {
        Refusal::Server(number) => DriverError::LoginRefused(Box::new(ServerDiagnostics::new(
            Some(ServerCode::Oracle { number }),
            server_reason(number),
        ))),
        Refusal::Malformed(detail) => protocol(detail),
    }
}

// The server sends the number alone.
fn server_reason(number: u32) -> &'static str {
    match number {
        12649 => "Unknown encryption or data integrity algorithm",
        12650 => "No common encryption or data integrity algorithm",
        12660 => "Encryption or crypto-checksumming parameters incompatible",
        12269 => "Client uses weak encryption/crypto-checksumming version",
        _ => "The server refused to agree on network encryption",
    }
}

fn protocol(detail: &str) -> DriverError {
    DriverError::Protocol(format!("network encryption: {detail}"))
}

#[cfg(test)]
#[path = "tests.rs"]
pub(crate) mod tests;
