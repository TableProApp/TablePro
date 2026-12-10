use super::bitmap::Bitmap;
use super::lane::{Incoming, Lane, LaneKind};
use crate::value::{Value, ValueRef};

// Outside every `LaneKind`.
const NULL_KIND: u8 = u8::MAX;
// A cell of a mixed column keeps its kind and its place in that kind's lane.
const MIXED_CELL_BYTES: u64 = (size_of::<u8>() + size_of::<u32>()) as u64;

// One lane while every value has one kind; a kind byte per cell only once a second kind arrives.
#[derive(Debug, Clone, Default)]
pub(super) struct Column {
    valid: Bitmap,
    data: Data,
}

#[derive(Debug, Clone, Default)]
enum Data {
    // No value yet, only nulls.
    #[default]
    Empty,
    Lane(Lane),
    Mixed(Mixed),
}

#[derive(Debug, Clone, Default)]
struct Mixed {
    kinds: Vec<u8>,
    slots: Vec<u32>,
    lanes: Vec<Lane>,
}

impl Column {
    pub(super) fn len(&self) -> usize {
        self.valid.len()
    }

    pub(super) fn push(&mut self, cell: Incoming<'_>) {
        let Some(kind) = cell.lane_kind() else {
            self.push_null();
            return;
        };
        if let Data::Empty = self.data {
            let mut lane = Lane::new(kind);
            (0..self.len()).for_each(|_| lane.push_default());
            self.data = Data::Lane(lane);
        }
        let cell = match &mut self.data {
            Data::Lane(lane) if lane.kind() == kind => match lane.push(cell) {
                Ok(()) => {
                    self.valid.push(true);
                    return;
                }
                Err(cell) => cell,
            },
            _ => cell,
        };
        self.make_mixed();
        if let Data::Mixed(mixed) = &mut self.data {
            mixed.push(kind, cell);
        }
        self.valid.push(true);
    }

    pub(super) fn push_null(&mut self) {
        match &mut self.data {
            Data::Empty => {}
            Data::Lane(lane) => lane.push_default(),
            Data::Mixed(mixed) => {
                mixed.kinds.push(NULL_KIND);
                mixed.slots.push(0);
            }
        }
        self.valid.push(false);
    }

    // Pads with nulls to `rows`, or drops a cell pushed twice in one row.
    pub(super) fn fit(&mut self, rows: usize) {
        if self.len() > rows {
            tracing::warn!(
                cells = self.len(),
                rows,
                "a column was given more cells than its batch has rows"
            );
            self.truncate(rows);
        }
        while self.len() < rows {
            self.push_null();
        }
    }

    pub(super) fn get(&self, row: usize) -> ValueRef<'_> {
        if !self.valid.get(row) {
            return ValueRef::Null;
        }
        match &self.data {
            Data::Empty => ValueRef::Null,
            Data::Lane(lane) => lane.get(row),
            Data::Mixed(mixed) => mixed.get(row),
        }
    }

    pub(super) fn take(&mut self, row: usize) -> Value {
        if !self.valid.get(row) {
            return Value::Null;
        }
        match &mut self.data {
            Data::Empty => Value::Null,
            Data::Lane(lane) => take_from(lane, row),
            Data::Mixed(mixed) => match mixed.slot(row) {
                Some((lane, slot)) => mixed
                    .lanes
                    .get_mut(lane)
                    .map_or(Value::Null, |lane| take_from(lane, slot)),
                None => Value::Null,
            },
        }
    }

    pub(super) fn cell_bytes(&self, row: usize) -> u64 {
        match &self.data {
            Data::Empty => 0,
            Data::Lane(lane) => lane.cell_bytes(row),
            Data::Mixed(mixed) => {
                MIXED_CELL_BYTES
                    + mixed
                        .slot(row)
                        .and_then(|(lane, slot)| Some(mixed.lanes.get(lane)?.cell_bytes(slot)))
                        .unwrap_or(0)
            }
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        match &self.data {
            Data::Empty => 0,
            Data::Lane(lane) => lane.bytes(),
            Data::Mixed(mixed) => {
                mixed.kinds.len() as u64 * MIXED_CELL_BYTES + mixed.lanes.iter().map(Lane::bytes).sum::<u64>()
            }
        }
    }

    // A value no typed lane keeps (bits, an array, an opaque or undecodable value, a leap second) sits in a `Value`
    // lane; a spill has no encoding for one, so a column holding one cannot spill.
    pub(super) fn holds_opaque(&self) -> bool {
        match &self.data {
            Data::Empty => false,
            Data::Lane(lane) => lane.kind() == LaneKind::Value,
            Data::Mixed(mixed) => mixed.lanes.iter().any(|lane| lane.kind() == LaneKind::Value),
        }
    }

    pub(super) fn truncate(&mut self, rows: usize) {
        if rows >= self.len() {
            return;
        }
        self.valid.truncate(rows);
        match &mut self.data {
            Data::Empty => {}
            Data::Lane(lane) => lane.truncate(rows),
            Data::Mixed(mixed) => mixed.truncate(rows),
        }
    }

    pub(super) fn fits(&self, other: &Column) -> bool {
        match (&self.data, &other.data) {
            (Data::Lane(left), Data::Lane(right)) if left.kind() == right.kind() => left.fits(right),
            _ => u32::try_from(self.bytes().saturating_add(other.bytes())).is_ok(),
        }
    }

    // `rows` is this column's length; `fits` was checked.
    pub(super) fn extend(&mut self, other: Column, rows: usize) {
        self.fit(rows);
        let Column { valid, data } = other;
        let empty = matches!(self.data, Data::Empty);
        let same_lane =
            matches!((&self.data, &data), (Data::Lane(left), Data::Lane(right)) if left.kind() == right.kind());
        match data {
            Data::Empty => {
                (0..valid.len()).for_each(|_| self.push_null());
                return;
            }
            Data::Lane(lane) if empty => {
                let mut padded = Lane::new(lane.kind());
                (0..rows).for_each(|_| padded.push_default());
                padded.extend(&lane);
                self.data = Data::Lane(padded);
            }
            Data::Lane(right) if same_lane => {
                if let Data::Lane(left) = &mut self.data {
                    left.extend(&right);
                }
            }
            data => {
                self.make_mixed();
                let mut next = Column {
                    valid: valid.clone(),
                    data,
                };
                next.make_mixed();
                if let (Data::Mixed(left), Data::Mixed(right)) = (&mut self.data, next.data) {
                    left.extend(right);
                }
            }
        }
        self.valid.extend(&valid);
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.valid.shrink_to_fit();
        match &mut self.data {
            Data::Empty => {}
            Data::Lane(lane) => lane.shrink_to_fit(),
            Data::Mixed(mixed) => {
                mixed.kinds.shrink_to_fit();
                mixed.slots.shrink_to_fit();
                mixed.lanes.iter_mut().for_each(Lane::shrink_to_fit);
            }
        }
    }

    fn make_mixed(&mut self) {
        let mut mixed = Mixed::default();
        match std::mem::take(&mut self.data) {
            Data::Mixed(already) => mixed = already,
            Data::Empty => {
                mixed.kinds = vec![NULL_KIND; self.len()];
                mixed.slots = vec![0; self.len()];
            }
            Data::Lane(mut lane) => {
                let kind = lane.kind();
                for row in 0..self.len() {
                    if !self.valid.get(row) {
                        mixed.kinds.push(NULL_KIND);
                        mixed.slots.push(0);
                        continue;
                    }
                    match kind {
                        LaneKind::Value => mixed.push(kind, Incoming::Owned(take_from(&mut lane, row))),
                        _ => mixed.push(kind, Incoming::Ref(lane.get(row))),
                    }
                }
            }
        }
        self.data = Data::Mixed(mixed);
    }
}

// A value kept whole moves out; any other is read.
fn take_from(lane: &mut Lane, index: usize) -> Value {
    if lane.kind() == LaneKind::Value
        && let Some(values) = lane.values_mut()
    {
        return values.take(index);
    }
    lane.get(index).to_value()
}

impl Mixed {
    fn lane_index(&mut self, kind: LaneKind) -> usize {
        match self.lanes.iter().position(|lane| lane.kind() == kind) {
            Some(index) => index,
            None => {
                self.lanes.push(Lane::new(kind));
                self.lanes.len() - 1
            }
        }
    }

    // A cell its kind's lane cannot take, text past u32 offsets, goes whole into the `Value` lane.
    fn push(&mut self, kind: LaneKind, cell: Incoming<'_>) {
        let index = self.lane_index(kind);
        let (index, cell) = match self.lanes.get_mut(index).map(|lane| (lane.len(), lane.push(cell))) {
            Some((slot, Ok(()))) => {
                self.record(kind, slot);
                return;
            }
            Some((_, Err(cell))) => (self.lane_index(LaneKind::Value), cell),
            None => return,
        };
        if let Some(lane) = self.lanes.get_mut(index) {
            let slot = lane.len();
            if lane.push(cell).is_ok() {
                self.record(LaneKind::Value, slot);
            }
        }
    }

    fn record(&mut self, kind: LaneKind, slot: usize) {
        self.kinds.push(kind as u8);
        self.slots.push(u32::try_from(slot).unwrap_or(u32::MAX));
    }

    fn slot(&self, row: usize) -> Option<(usize, usize)> {
        let kind = *self.kinds.get(row)?;
        if kind == NULL_KIND {
            return None;
        }
        let lane = self.lanes.iter().position(|lane| lane.kind() as u8 == kind)?;
        Some((lane, *self.slots.get(row)? as usize))
    }

    fn get(&self, row: usize) -> ValueRef<'_> {
        self.slot(row)
            .and_then(|(lane, slot)| Some(self.lanes.get(lane)?.get(slot)))
            .unwrap_or(ValueRef::Null)
    }

    fn truncate(&mut self, rows: usize) {
        self.kinds.truncate(rows);
        self.slots.truncate(rows);
        for lane in &mut self.lanes {
            let kind = lane.kind() as u8;
            let kept = self.kinds.iter().filter(|cell| **cell == kind).count();
            lane.truncate(kept);
        }
    }

    fn extend(&mut self, other: Mixed) {
        let Mixed { kinds, slots, lanes } = other;
        let mut bases = Vec::with_capacity(lanes.len());
        for lane in lanes {
            let index = self.lane_index(lane.kind());
            let Some(target) = self.lanes.get_mut(index) else {
                continue;
            };
            bases.push((lane.kind() as u8, target.len()));
            target.extend(&lane);
        }
        for (kind, slot) in kinds.into_iter().zip(slots) {
            let base = bases
                .iter()
                .find(|(lane, _)| *lane == kind)
                .map_or(0, |(_, base)| *base);
            self.kinds.push(kind);
            self.slots
                .push(slot.saturating_add(u32::try_from(base).unwrap_or(u32::MAX)));
        }
    }
}
