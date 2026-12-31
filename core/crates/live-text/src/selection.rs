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

    // Text inserted right at a caret or at the edge of a selection stays outside it.
    pub(crate) fn moved(self, shape: &Shape) -> Self {
        if self.anchor == self.head {
            return Self::caret(shape.moved(self.head, Stick::Before));
        }
        let start = shape.moved(self.anchor.min(self.head), Stick::After);
        let end = shape.moved(self.anchor.max(self.head), Stick::Before);
        if self.anchor < self.head {
            Self {
                anchor: start,
                head: end,
            }
        } else {
            Self {
                anchor: end,
                head: start,
            }
        }
    }

    pub(crate) fn fits(self, length: u32) -> bool {
        self.anchor <= length && self.head <= length
    }
}

pub(crate) fn move_all(selections: &mut [Selection], shape: &Shape) {
    if shape.is_empty() {
        return;
    }
    for selection in selections {
        *selection = selection.moved(shape);
    }
}
