use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::digest::{SHA1_FOR_LEGACY_USE_ONLY, SHA256, SHA384, SHA512, digest};
use md5::{Digest, Md5};

use super::cipher::{BLOCK, ChainedCipher};
use super::rc4::Rc4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChecksumKind {
    Sha512,
    Sha384,
    Sha256,
    Sha1,
    Md5,
}

impl ChecksumKind {
    // A server before 12.1 knows only the last two.
    pub(super) const ALL: [Self; 5] = [Self::Sha512, Self::Sha384, Self::Sha256, Self::Sha1, Self::Md5];

    pub(super) fn id(self) -> u8 {
        match self {
            Self::Md5 => 1,
            Self::Sha1 => 3,
            Self::Sha512 => 4,
            Self::Sha256 => 5,
            Self::Sha384 => 6,
        }
    }

    pub(super) fn with_id(id: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    fn len(self) -> usize {
        match self {
            Self::Md5 => 16,
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    fn hash(self, data: &[u8]) -> Vec<u8> {
        let algorithm = match self {
            Self::Md5 => return Md5::digest(data).to_vec(),
            Self::Sha1 => &SHA1_FOR_LEGACY_USE_ONLY,
            Self::Sha256 => &SHA256,
            Self::Sha384 => &SHA384,
            Self::Sha512 => &SHA512,
        };
        digest(algorithm, data).as_ref().to_vec()
    }
}

// Each side signs what it sends with masks of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sender {
    Client,
    Server,
}

impl Sender {
    fn mark(self) -> u8 {
        match self {
            Self::Client => 90,
            Self::Server => 180,
        }
    }
}

// The hash of a packet and of a mask only the two ends can work out.
pub(super) struct Checksum {
    kind: ChecksumKind,
    masks: Masks,
}

impl Checksum {
    pub(super) fn new(kind: ChecksumKind, secret: &[u8], iv: &[u8], sender: Sender) -> Option<Self> {
        let masks = match kind {
            ChecksumKind::Md5 | ChecksumKind::Sha1 => Masks::rc4(secret, iv, sender)?,
            ChecksumKind::Sha256 | ChecksumKind::Sha384 | ChecksumKind::Sha512 => {
                Masks::aes(secret, iv, sender, kind.len())?
            }
        };
        Some(Self { kind, masks })
    }

    pub(super) fn len(&self) -> usize {
        self.kind.len()
    }

    pub(super) fn append(&mut self, data: &mut Vec<u8>) -> Option<()> {
        let hash = self.next_hash(data)?;
        data.extend_from_slice(&hash);
        Some(())
    }

    // None when the packet is not the next one the sender signed.
    pub(super) fn strip(&mut self, data: &mut Vec<u8>) -> Option<()> {
        let sent = data.split_off(data.len().checked_sub(self.len())?);
        let hash = self.next_hash(data)?;
        verify_slices_are_equal(&hash, &sent).ok()
    }

    // Both ends start new masks after a break.
    pub(super) fn restart(&mut self) -> Option<()> {
        self.masks.restart()
    }

    fn next_hash(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let mask = self.masks.next(self.kind.len())?;
        let mut signed = Vec::with_capacity(data.len() + mask.len());
        signed.extend_from_slice(data);
        signed.extend_from_slice(&mask);
        Some(self.kind.hash(&signed))
    }
}

enum Masks {
    Rc4 {
        sender: Sender,
        keys: Rc4,
        stream: Rc4,
    },
    Aes {
        sender: Sender,
        keys: Box<ChainedCipher>,
        seed: [u8; 2 * BLOCK],
        stream: Box<ChainedCipher>,
        mask: Vec<u8>,
    },
}

const SECRET_USED: usize = 5;

impl Masks {
    fn rc4(secret: &[u8], iv: &[u8], sender: Sender) -> Option<Self> {
        let mut key = secret.last_chunk::<SECRET_USED>()?.to_vec();
        key.push(0xFF);
        key.extend_from_slice(iv);
        let mut keys = Rc4::new(&key);
        let stream = Self::rc4_stream(&mut keys, sender);
        Some(Self::Rc4 { sender, keys, stream })
    }

    fn rc4_stream(keys: &mut Rc4, sender: Sender) -> Rc4 {
        let mut key = keys.keystream(SECRET_USED);
        key.push(sender.mark());
        Rc4::new(&key)
    }

    fn aes(secret: &[u8], iv: &[u8], sender: Sender, len: usize) -> Option<Self> {
        let mut key = [0; BLOCK];
        key[..SECRET_USED].copy_from_slice(secret.first_chunk::<SECRET_USED>()?);
        key[SECRET_USED] = 0xFF;
        let mut keys = Box::new(ChainedCipher::new(&key, *iv.first_chunk()?)?);
        let mut seed = [0; 2 * BLOCK];
        let stream = Self::aes_stream(&mut keys, &mut seed, sender)?;
        Some(Self::Aes {
            sender,
            keys,
            seed,
            stream,
            mask: vec![0; len],
        })
    }

    fn aes_stream(keys: &mut ChainedCipher, seed: &mut [u8; 2 * BLOCK], sender: Sender) -> Option<Box<ChainedCipher>> {
        keys.encrypt(seed)?;
        let (mut key, iv) = (*seed.first_chunk::<BLOCK>()?, *seed.last_chunk::<BLOCK>()?);
        *keys = ChainedCipher::new(&key, iv)?;
        key[SECRET_USED] = sender.mark();
        ChainedCipher::new(&key, iv).map(Box::new)
    }

    fn next(&mut self, len: usize) -> Option<Vec<u8>> {
        match self {
            Self::Rc4 { stream, .. } => Some(stream.keystream(len)),
            Self::Aes { stream, mask, .. } => {
                stream.encrypt(mask)?;
                Some(mask.clone())
            }
        }
    }

    fn restart(&mut self) -> Option<()> {
        match self {
            Self::Rc4 { sender, keys, stream } => *stream = Self::rc4_stream(keys, *sender),
            Self::Aes {
                sender,
                keys,
                seed,
                stream,
                ..
            } => *stream = Self::aes_stream(keys, seed, *sender)?,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(kind: ChecksumKind) -> (Checksum, Checksum) {
        let secret: Vec<u8> = (0..64).collect();
        let iv: Vec<u8> = (0xF0..=0xFF).collect();
        let end = || Checksum::new(kind, &secret, &iv, Sender::Server).unwrap();
        (end(), end())
    }

    fn signed(checksum: &mut Checksum) -> Vec<u8> {
        let mut data = b"a row".to_vec();
        checksum.append(&mut data).unwrap();
        data
    }

    #[test]
    fn packets_are_checked_in_the_order_they_were_signed() {
        for kind in ChecksumKind::ALL {
            let (mut sender, mut receiver) = pair(kind);
            let packets: Vec<_> = (0..3).map(|_| signed(&mut sender)).collect();
            assert_ne!(packets[0], packets[1], "{kind:?}");
            for mut packet in packets.clone() {
                receiver.strip(&mut packet).unwrap();
                assert_eq!(packet, b"a row");
            }
            assert_eq!(
                receiver.strip(&mut packets[0].clone()),
                None,
                "{kind:?} took a packet twice"
            );
        }
    }

    #[test]
    fn a_break_moves_both_ends_to_new_masks() {
        for kind in ChecksumKind::ALL {
            let (mut sender, mut receiver) = pair(kind);
            receiver.strip(&mut signed(&mut sender)).unwrap();
            sender.restart().unwrap();
            receiver.restart().unwrap();
            receiver.strip(&mut signed(&mut sender)).unwrap();
            sender.restart().unwrap();
            assert_eq!(receiver.strip(&mut signed(&mut sender)), None, "{kind:?}");
        }
    }

    #[test]
    fn a_changed_or_short_packet_is_refused() {
        for kind in ChecksumKind::ALL {
            let (mut sender, mut receiver) = pair(kind);
            let mut packet = signed(&mut sender);
            packet[0] ^= 1;
            assert_eq!(receiver.strip(&mut packet), None, "{kind:?}");
            assert_eq!(receiver.strip(&mut vec![0; 3]), None, "{kind:?}");
        }
    }
}
