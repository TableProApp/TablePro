#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Op {
    pub keep: u32,
    pub insert: u32,
    pub delete: u32,
    /// The insert goes on right behind text its writer typed, so nobody else's may come between.
    pub continues: bool,
}

// A change without its text: enough to adjust another change, and all the history keeps.
//
// One change has one list of ops. An insert stands before the text deleted at its place, and an op with nothing to keep
// follows only a delete, and only to insert.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    before: u32,
    after: u32,
    ops: Vec<Op>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum First {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stick {
    Before,
    After,
}

#[derive(Clone, Copy)]
pub(crate) enum Part {
    Keep(u32),
    Insert(u32),
    Delete(u32),
    End,
}

impl Shape {
    pub fn identity(length: u32) -> Self {
        Self {
            before: length,
            after: length,
            ops: Vec::new(),
        }
    }

    pub fn new(before: u32, ops: &[Op]) -> Option<Self> {
        let mut used = 0u32;
        let mut inserted = 0u32;
        let mut last: Option<&Op> = None;
        for op in ops {
            let follows = op.keep > 0 || last.is_none_or(|last| last.delete > 0 && op.insert > 0);
            if !follows || (op.insert == 0 && (op.delete == 0 || op.continues)) {
                return None;
            }
            used = used.checked_add(op.keep)?.checked_add(op.delete)?;
            inserted = inserted.checked_add(op.insert)?;
            last = Some(op);
        }
        if used > before {
            return None;
        }
        let deleted: u32 = ops.iter().map(|op| op.delete).sum();
        Some(Self {
            before,
            after: (before - deleted).checked_add(inserted)?,
            ops: ops.to_vec(),
        })
    }

    pub fn before(&self) -> u32 {
        self.before
    }

    pub fn after(&self) -> u32 {
        self.after
    }

    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    pub(crate) fn ops_mut(&mut self) -> &mut [Op] {
        &mut self.ops
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    // A batch does not say how long its text was. It fits any text that is long enough.
    pub(crate) fn fitted_to(mut self, length: u32) -> Option<Self> {
        let used: u32 = self.ops.iter().map(|op| op.keep + op.delete).sum();
        if used > length {
            return None;
        }
        let deleted: u32 = self.ops.iter().map(|op| op.delete).sum();
        let inserted: u32 = self.ops.iter().map(|op| op.insert).sum();
        self.after = (length - deleted).checked_add(inserted)?;
        self.before = length;
        Some(self)
    }

    // Both start from one text. Returns `left` for the text after `right`, and `right` for the text after `left`.
    // Of two inserts at one place, the one that continues its writer's text stands first, then `first`'s.
    pub(crate) fn rebase(left: &Self, right: &Self, first: First) -> (Self, Self) {
        debug_assert_eq!(left.before, right.before);
        let (mut l, mut r) = (Walk::new(left), Walk::new(right));
        let (mut new_left, mut new_right) = (Builder::default(), Builder::default());
        loop {
            match (l.next(), r.next()) {
                (Part::Insert(n), Part::Insert(_)) if first_of(l.continues(), r.continues(), first) == First::Left => {
                    new_left.insert(n, l.continues());
                    new_right.keep(n);
                    l.take(n);
                }
                (_, Part::Insert(n)) => {
                    new_right.insert(n, r.continues());
                    new_left.keep(n);
                    r.take(n);
                }
                (Part::Insert(n), _) => {
                    new_left.insert(n, l.continues());
                    new_right.keep(n);
                    l.take(n);
                }
                (Part::End, _) | (_, Part::End) => break,
                (Part::Keep(a), Part::Keep(b)) => {
                    let n = a.min(b);
                    new_left.keep(n);
                    new_right.keep(n);
                    l.take(n);
                    r.take(n);
                }
                (Part::Delete(a), Part::Keep(b)) => {
                    let n = a.min(b);
                    new_left.delete(n);
                    l.take(n);
                    r.take(n);
                }
                (Part::Keep(a), Part::Delete(b)) => {
                    let n = a.min(b);
                    new_right.delete(n);
                    l.take(n);
                    r.take(n);
                }
                (Part::Delete(a), Part::Delete(b)) => {
                    let n = a.min(b);
                    l.take(n);
                    r.take(n);
                }
            }
        }
        (new_left.finish(), new_right.finish())
    }

    // Where each insert stands in the text after.
    pub(crate) fn inserted(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let mut at = 0;
        self.ops.iter().filter_map(move |op| {
            let start = at + op.keep;
            at = start + op.insert;
            (op.insert > 0).then_some((start, at))
        })
    }

    // `run` is this writer's own text in the text before, sorted by the ends.
    pub(crate) fn mark_continued(&mut self, run: &[(u32, u32)]) {
        let mut at = 0;
        for op in &mut self.ops {
            at += op.keep;
            op.continues = op.insert > 0 && run.binary_search_by_key(&at, |(_, end)| *end).is_ok();
            at += op.delete;
        }
    }

    pub(crate) fn mover(&self) -> Mover<'_> {
        Mover {
            ops: &self.ops,
            old: 0,
            new: 0,
        }
    }
}

// Moves positions into the text after. They have to come in order, `Before` ahead of `After` at one place.
pub(crate) struct Mover<'a> {
    ops: &'a [Op],
    // Where the first of `ops` starts, in the text before and after.
    old: u32,
    new: u32,
}

impl Mover<'_> {
    pub fn moved(&mut self, position: u32, stick: Stick) -> u32 {
        while let [op, rest @ ..] = self.ops {
            let (old, new) = (self.old + op.keep, self.new + op.keep);
            if position < old {
                return new - (old - position);
            }
            if position == old && stick == Stick::Before {
                return new;
            }
            if position < old + op.delete {
                return new + op.insert;
            }
            self.old = old + op.delete;
            self.new = new + op.insert;
            self.ops = rest;
        }
        self.new + (position - self.old)
    }
}

fn first_of(left_continues: bool, right_continues: bool, first: First) -> First {
    match (left_continues, right_continues) {
        (true, false) => First::Left,
        (false, true) => First::Right,
        _ => first,
    }
}

#[derive(Default)]
pub(crate) struct Builder {
    before: u32,
    after: u32,
    kept: u32,
    ops: Vec<Op>,
}

impl Builder {
    pub fn keep(&mut self, n: u32) {
        self.before += n;
        self.after += n;
        self.kept += n;
    }

    pub fn insert(&mut self, n: u32, continues: bool) {
        if n == 0 {
            return;
        }
        self.after += n;
        match self.ops.last_mut() {
            Some(last) if self.kept == 0 && last.delete == 0 => last.insert += n,
            _ => self.push(n, 0, continues),
        }
    }

    pub fn delete(&mut self, n: u32) {
        if n == 0 {
            return;
        }
        self.before += n;
        match self.ops.last_mut() {
            Some(last) if self.kept == 0 => last.delete += n,
            _ => self.push(0, n, false),
        }
    }

    pub fn finish(self) -> Shape {
        Shape {
            before: self.before,
            after: self.after,
            ops: self.ops,
        }
    }

    fn push(&mut self, insert: u32, delete: u32, continues: bool) {
        self.ops.push(Op {
            keep: std::mem::take(&mut self.kept),
            insert,
            delete,
            continues,
        });
    }
}

pub(crate) struct Walk<'a> {
    ops: std::slice::Iter<'a, Op>,
    op: Op,
    tail: u32,
}

impl<'a> Walk<'a> {
    pub fn new(shape: &'a Shape) -> Self {
        let used: u32 = shape.ops.iter().map(|op| op.keep + op.delete).sum();
        Self {
            ops: shape.ops.iter(),
            op: Op::default(),
            tail: shape.before - used,
        }
    }

    pub fn next(&mut self) -> Part {
        loop {
            if self.op.keep > 0 {
                return Part::Keep(self.op.keep);
            }
            if self.op.insert > 0 {
                return Part::Insert(self.op.insert);
            }
            if self.op.delete > 0 {
                return Part::Delete(self.op.delete);
            }
            match self.ops.next() {
                Some(op) => self.op = *op,
                None if self.tail > 0 => self.op.keep = std::mem::take(&mut self.tail),
                None => return Part::End,
            }
        }
    }

    pub fn continues(&self) -> bool {
        self.op.continues
    }

    pub fn take(&mut self, n: u32) {
        let part = if self.op.keep > 0 {
            &mut self.op.keep
        } else if self.op.insert > 0 {
            &mut self.op.insert
        } else {
            &mut self.op.delete
        };
        *part -= n;
    }
}
