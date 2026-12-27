use aws_lc_rs::cipher::{
    AES_128, AES_128_KEY_LEN, AES_192, AES_192_KEY_LEN, AES_256, AES_256_KEY_LEN, Algorithm, DecryptingKey,
    DecryptionContext, EncryptingKey, EncryptionContext, UnboundCipherKey,
};
use aws_lc_rs::iv::FixedLength;

pub(super) const BLOCK: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CipherKind {
    Aes256,
    Aes192,
    Aes128,
}

impl CipherKind {
    pub(super) const ALL: [Self; 3] = [Self::Aes256, Self::Aes192, Self::Aes128];

    pub(super) fn id(self) -> u8 {
        match self {
            Self::Aes128 => 15,
            Self::Aes192 => 16,
            Self::Aes256 => 17,
        }
    }

    pub(super) fn with_id(id: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    fn algorithm(self) -> (&'static Algorithm, usize) {
        match self {
            Self::Aes128 => (&AES_128, AES_128_KEY_LEN),
            Self::Aes192 => (&AES_192, AES_192_KEY_LEN),
            Self::Aes256 => (&AES_256, AES_256_KEY_LEN),
        }
    }

    // None when the shared secret is shorter than the key.
    fn key(self, secret: &[u8]) -> Option<UnboundCipherKey> {
        let (algorithm, length) = self.algorithm();
        UnboundCipherKey::new(algorithm, secret.get(..length)?).ok()
    }
}

// Oracle starts every packet from an IV of zeroes, pads with zeroes and puts the count of them, plus one, at the end.
pub(super) struct Encryptor(EncryptingKey);

impl Encryptor {
    pub(super) fn new(kind: CipherKind, secret: &[u8]) -> Option<Self> {
        EncryptingKey::cbc(kind.key(secret)?).ok().map(Self)
    }

    pub(super) fn encrypt(&self, data: &mut Vec<u8>) -> Option<()> {
        let padded = data.len().next_multiple_of(BLOCK);
        let padding = u8::try_from(padded - data.len()).ok()?;
        data.resize(padded, 0);
        self.0
            .less_safe_encrypt(data, EncryptionContext::Iv128(FixedLength::from([0; BLOCK])))
            .ok()?;
        data.push(padding + 1);
        Some(())
    }
}

pub(super) struct Decryptor(DecryptingKey);

impl Decryptor {
    pub(super) fn new(kind: CipherKind, secret: &[u8]) -> Option<Self> {
        DecryptingKey::cbc(kind.key(secret)?).ok().map(Self)
    }

    pub(super) fn decrypt(&self, data: &mut Vec<u8>) -> Option<()> {
        let padding = usize::from(data.pop()?)
            .checked_sub(1)
            .filter(|padding| *padding < BLOCK)?;
        self.0
            .decrypt(data, DecryptionContext::Iv128(FixedLength::from([0; BLOCK])))
            .ok()?;
        data.truncate(data.len().checked_sub(padding)?);
        Some(())
    }
}

// AES-128-CBC whose chain goes on from one call to the next, which makes a stream of masks.
pub(super) struct ChainedCipher {
    key: EncryptingKey,
    iv: [u8; BLOCK],
}

impl ChainedCipher {
    pub(super) fn new(key: &[u8; BLOCK], iv: [u8; BLOCK]) -> Option<Self> {
        let key = EncryptingKey::cbc(UnboundCipherKey::new(&AES_128, key).ok()?).ok()?;
        Some(Self { key, iv })
    }

    pub(super) fn encrypt(&mut self, data: &mut [u8]) -> Option<()> {
        self.key
            .less_safe_encrypt(data, EncryptionContext::Iv128(FixedLength::from(self.iv)))
            .ok()?;
        self.iv = *data.last_chunk()?;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_of_any_length_comes_back_whole() {
        for kind in CipherKind::ALL {
            let secret: Vec<u8> = (0..64).collect();
            let (encryptor, decryptor) = (
                Encryptor::new(kind, &secret).unwrap(),
                Decryptor::new(kind, &secret).unwrap(),
            );
            for length in [0_usize, 1, 15, 16, 17, 100] {
                let plain = vec![7; length];
                let mut data = plain.clone();
                encryptor.encrypt(&mut data).unwrap();
                let padding = length.next_multiple_of(BLOCK) - length;
                assert_eq!(usize::from(*data.last().unwrap()), padding + 1);
                assert_eq!(data.len() % BLOCK, 1);
                decryptor.decrypt(&mut data).unwrap();
                assert_eq!(data, plain);
            }
        }
    }

    #[test]
    fn a_damaged_packet_is_refused() {
        let decryptor = Decryptor::new(CipherKind::Aes128, &[0; 16]).unwrap();
        for damaged in [&[][..], &[5], &[0; 17], &[0; 10], &[18; 17], &[1; 16]] {
            assert_eq!(decryptor.decrypt(&mut damaged.to_vec()), None, "{damaged:?}");
        }
    }

    #[test]
    fn a_secret_shorter_than_the_key_makes_no_cipher() {
        assert!(Encryptor::new(CipherKind::Aes256, &[0; 31]).is_none());
        assert!(Decryptor::new(CipherKind::Aes128, &[0; 16]).is_some());
    }
}
