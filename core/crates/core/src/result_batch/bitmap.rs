// Bits past `len` stay zero, so two maps join word by word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Bitmap {
    words: Vec<u64>,
    len: usize,
}

impl Bitmap {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn get(&self, index: usize) -> bool {
        index < self.len
            && self
                .words
                .get(index / 64)
                .is_some_and(|word| word >> (index % 64) & 1 == 1)
    }

    pub(super) fn push(&mut self, bit: bool) {
        if self.len.is_multiple_of(64) {
            self.words.push(0);
        }
        if bit && let Some(word) = self.words.last_mut() {
            *word |= 1 << (self.len % 64);
        }
        self.len += 1;
    }

    #[cfg(test)]
    pub(super) fn push_n(&mut self, bit: bool, count: usize) {
        for _ in 0..count {
            self.push(bit);
        }
    }

    pub(super) fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        self.len = len;
        self.words.truncate(len.div_ceil(64));
        if let Some(word) = self.words.last_mut()
            && !len.is_multiple_of(64)
        {
            *word &= (1 << (len % 64)) - 1;
        }
    }

    pub(super) fn extend(&mut self, other: &Bitmap) {
        let shift = self.len % 64;
        if shift == 0 {
            self.words.extend_from_slice(&other.words);
        } else {
            for word in &other.words {
                if let Some(last) = self.words.last_mut() {
                    *last |= word << shift;
                }
                self.words.push(word >> (64 - shift));
            }
        }
        self.len += other.len;
        self.words.truncate(self.len.div_ceil(64));
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.words.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(pattern: &[bool]) -> Bitmap {
        let mut map = Bitmap::default();
        pattern.iter().for_each(|bit| map.push(*bit));
        map
    }

    fn read(map: &Bitmap) -> Vec<bool> {
        (0..map.len()).map(|index| map.get(index)).collect()
    }

    #[test]
    fn maps_join_at_any_offset_and_keep_every_bit() {
        for head in [0, 1, 63, 64, 65, 130] {
            for tail in [0, 1, 63, 64, 100] {
                let left: Vec<bool> = (0..head).map(|index| index % 3 == 0).collect();
                let right: Vec<bool> = (0..tail).map(|index| index % 5 != 1).collect();
                let mut joined = bits(&left);
                joined.extend(&bits(&right));

                let expected: Vec<bool> = left.iter().chain(&right).copied().collect();
                assert_eq!(read(&joined), expected, "{head} then {tail}");
                assert_eq!(joined, bits(&expected), "{head} then {tail}");
            }
        }
    }

    #[test]
    fn a_truncated_map_clears_the_bits_it_dropped() {
        let mut map = bits(&[true; 70]);
        map.truncate(3);
        map.push(false);
        map.push_n(true, 2);

        assert_eq!(read(&map), [true, true, true, false, true, true]);
        assert!(!map.get(6), "past the end reads as unset");
    }
}
