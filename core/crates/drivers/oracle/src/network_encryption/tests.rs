use super::checksum::ChecksumKind;
use super::cipher::CipherKind;
use super::negotiation::tests::answer;
use super::*;

const IV: [u8; 16] = [7; 16];

// RFC 2409's first group.
fn prime() -> Vec<u8> {
    let digits = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
                  020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
                  4FE1356D6D51C245E485B576625E7EC6F44C42E9A63A3620FFFFFFFFFFFFFFFF";
    BigUint::parse_bytes(digits.as_bytes(), 16).unwrap().to_bytes_be()
}

// The server's end of an agreement, which a relay test talks to as well.
pub(crate) struct Peer {
    exchange: KeyExchange,
    cipher: CipherKind,
    checksum: ChecksumKind,
}

impl Peer {
    const PRIVATE: [u8; 40] = [3; 40];

    pub(crate) fn new() -> Self {
        Self::choosing(CipherKind::Aes256, ChecksumKind::Sha256)
    }

    fn choosing(cipher: CipherKind, checksum: ChecksumKind) -> Self {
        let mut exchange = KeyExchange {
            generator: vec![2],
            prime: prime(),
            server_key: vec![4],
            iv: IV.to_vec(),
        };
        exchange.server_key = exchange.keys(&Self::PRIVATE).unwrap().0;
        Self {
            exchange,
            cipher,
            checksum,
        }
    }

    pub(crate) fn answer(&self) -> Vec<u8> {
        let KeyExchange {
            generator,
            prime,
            server_key,
            iv,
        } = &self.exchange;
        answer(
            self.cipher.id(),
            self.checksum.id(),
            Some([generator, prime, server_key, iv]),
        )
    }

    // Takes the packet the client's key came in.
    pub(crate) fn take_key(&self, message: &[u8]) -> (Seal, Unseal) {
        let client = KeyExchange {
            generator: vec![2],
            prime: prime(),
            server_key: message[message.len() - self.exchange.prime.len()..].to_vec(),
            iv: IV.to_vec(),
        };
        let (_, secret) = client.keys(&Self::PRIVATE).unwrap();
        let checksum = |sender| Some(Checksum::new(self.checksum, &secret, &IV, sender).unwrap());
        (
            Seal {
                cipher: Encryptor::new(self.cipher, &secret),
                checksum: checksum(Sender::Server),
            },
            Unseal {
                cipher: Decryptor::new(self.cipher, &secret),
                checksum: checksum(Sender::Client),
            },
        )
    }
}

#[test]
fn both_ends_agree_on_a_key_and_read_each_other() {
    for cipher in CipherKind::ALL {
        for checksum in ChecksumKind::ALL {
            let peer = Peer::choosing(cipher, checksum);
            let agreement = agree(&peer.answer(), OracleEncryption::Accepted).unwrap();
            let (mut seal, mut unseal) = agreement.protection.unwrap();
            let (mut server_seal, mut server_unseal) = peer.take_key(&agreement.client_key.unwrap());

            for payload in [&b"SELECT 1"[..], &[0; 5000], &[9]] {
                let sent = seal.seal(payload).unwrap();
                assert_eq!(server_unseal.unseal(&sent).unwrap(), payload);
                let sent = server_seal.seal(payload).unwrap();
                assert_eq!(unseal.unseal(&sent).unwrap(), payload);
            }
        }
    }
}

#[test]
fn a_changed_packet_ends_the_connection() {
    let peer = Peer::new();
    let agreement = agree(&peer.answer(), OracleEncryption::Accepted).unwrap();
    let (_, mut unseal) = agreement.protection.unwrap();
    let (mut server_seal, _) = peer.take_key(&agreement.client_key.unwrap());

    let mut sent = server_seal.seal(b"a row").unwrap();
    sent[0] ^= 1;

    assert!(matches!(unseal.unseal(&sent), Err(DriverError::Protocol(_))));
}

#[test]
fn a_sealed_piece_fills_the_packet_and_never_passes_it() {
    for cipher in CipherKind::ALL {
        for checksum in ChecksumKind::ALL {
            let peer = Peer::choosing(cipher, checksum);
            let agreement = agree(&peer.answer(), OracleEncryption::Accepted).unwrap();
            let (mut seal, _) = agreement.protection.unwrap();
            for room in [502, 503, 8182, 8190] {
                let capacity = seal.capacity(room);
                assert!(seal.seal(&vec![0; capacity]).unwrap().len() <= room);
                assert!(seal.seal(&vec![0; capacity + 1]).unwrap().len() > room);
            }
        }
    }
}

#[test]
fn a_server_that_picks_no_cipher_ends_a_connection_that_requires_one() {
    let clear = answer(0, 0, None);

    for lacking in [&clear, &answer(17, 0, None), &answer(0, 5, None)] {
        assert_eq!(
            agree(lacking, OracleEncryption::Required).err(),
            Some(DriverError::Config(ConfigError::OracleNetworkEncryption))
        );
    }
    assert!(agree(&clear, OracleEncryption::Requested).unwrap().protection.is_none());
}

#[test]
fn nothing_goes_out_in_the_clear_when_the_servers_key_is_unusable() {
    let prime = prime();
    let mut last = prime.clone();
    *last.last_mut().unwrap() -= 1;
    let missing = answer(17, 5, None);
    let guessable = [&[0][..], &[1], &last, &prime].map(|key| answer(17, 5, Some([&[2], &prime, key, &IV])));
    let long = answer(17, 5, Some([&[2], &[0xFF; 513], &[4], &IV]));
    let short = answer(17, 5, Some([&[2], &[0xFF; 16], &[4], &IV]));

    for unusable in guessable.into_iter().chain([missing, long, short]) {
        assert!(matches!(
            agree(&unusable, OracleEncryption::Accepted),
            Err(DriverError::Protocol(_))
        ));
    }
}
