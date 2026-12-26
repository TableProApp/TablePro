// Only the masks of the MD5 and SHA-1 checksums come from it. Nothing is encrypted with it.
pub(super) struct Rc4 {
    state: Box<[u8; 256]>,
    i: u8,
    j: u8,
}

impl Rc4 {
    pub(super) fn new(key: &[u8]) -> Self {
        let mut state = Box::new([0; 256]);
        for (value, slot) in (0..=u8::MAX).zip(state.iter_mut()) {
            *slot = value;
        }
        let mut j = 0_u8;
        for (i, key) in (0..256).zip(key.iter().cycle()) {
            j = j.wrapping_add(state[i]).wrapping_add(*key);
            state.swap(i, usize::from(j));
        }
        Self { state, i: 0, j: 0 }
    }

    pub(super) fn keystream(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next()).collect()
    }

    fn next(&mut self) -> u8 {
        self.i = self.i.wrapping_add(1);
        let i = usize::from(self.i);
        self.j = self.j.wrapping_add(self.state[i]);
        let j = usize::from(self.j);
        self.state.swap(i, j);
        self.state[usize::from(self.state[i].wrapping_add(self.state[j]))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6229, the 40-bit key 0x0102030405.
    #[test]
    fn the_keystream_is_the_one_the_rfc_lists() {
        let mut rc4 = Rc4::new(&[1, 2, 3, 4, 5]);
        assert_eq!(
            rc4.keystream(16),
            [
                0xb2, 0x39, 0x63, 0x05, 0xf0, 0x3d, 0xc0, 0x27, 0xcc, 0xc3, 0x52, 0x4a, 0x0a, 0x11, 0x18, 0xa8
            ]
        );
    }
}
