use std::cmp::Ordering;

use crate::shape::{Shape, Stick};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: u32,
    pub head: u32,
}

impl Selection {
    pub fn caret(at: u32) -> Self {
        Self { anchor: at, head: at }
    }

    pub(crate) fn fits(self, length: u32) -> bool {
        self.anchor <= length && self.head <= length
    }
}

// Text inserted right at a caret or at the edge of a selection stays outside it. One walk moves them all: a message
// holds up to 100 of them and may have to pass 500 batches.
pub(crate) fn move_all(selections: &mut [Selection], shape: &Shape) {
    if shape.is_empty() || selections.is_empty() {
        return;
    }
    let mut ends: Vec<(&mut u32, Stick)> = Vec::with_capacity(2 * selections.len());
    for Selection { anchor, head } in selections {
        let (first, second) = match (*anchor).cmp(head) {
            Ordering::Less => (Stick::After, Stick::Before),
            Ordering::Equal => (Stick::Before, Stick::Before),
            Ordering::Greater => (Stick::Before, Stick::After),
        };
        ends.push((anchor, first));
        ends.push((head, second));
    }
    ends.sort_unstable_by_key(|(at, stick)| (**at, *stick));
    let mut mover = shape.mover();
    for (at, stick) in ends {
        *at = mover.moved(*at, stick);
    }
}
