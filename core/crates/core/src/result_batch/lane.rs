use std::io::Write;
use std::str::FromStr;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Offset, TimeDelta, Timelike, Utc};

use crate::value::{
    OffsetTimestamp, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset, Value, ValueRef, WideInteger,
};

// What one lane holds. A column of one kind is one lane; a column that mixes kinds keeps a lane per kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum LaneKind {
    Bool,
    Int32,
    Int,
    UInt,
    Float32,
    Float64,
    Uuid,
    Date,
    Time,
    TimeTz,
    Timestamp,
    TimestampTz,
    Interval,
    Text,
    Json,
    Bytes,
    Decimal,
    WideInt,
    Value,
}

// A cell on its way into a lane: borrowed from the driver's buffer, or a value the driver already owns.
pub(super) enum Incoming<'a> {
    Ref(ValueRef<'a>),
    Owned(Value),
}

impl Incoming<'_> {
    // `None` for null. A kind no typed lane holds exactly goes whole into a `Value` lane.
    pub(super) fn lane_kind(&self) -> Option<LaneKind> {
        match self {
            Self::Ref(ValueRef::Value(value)) => owned_kind(value),
            Self::Owned(value) => owned_kind(value),
            Self::Ref(value) => ref_kind(value),
        }
    }

    fn into_value(self) -> Value {
        match self {
            Self::Ref(value) => value.to_value(),
            Self::Owned(value) => value,
        }
    }
}

fn ref_kind(value: &ValueRef<'_>) -> Option<LaneKind> {
    Some(match value {
        ValueRef::Null => return None,
        ValueRef::Bool(_) => LaneKind::Bool,
        ValueRef::Int32(_) => LaneKind::Int32,
        ValueRef::Int(_) => LaneKind::Int,
        ValueRef::UInt(_) => LaneKind::UInt,
        ValueRef::Float32(_) => LaneKind::Float32,
        ValueRef::Float64(_) => LaneKind::Float64,
        ValueRef::Uuid(_) => LaneKind::Uuid,
        ValueRef::Date(_) => LaneKind::Date,
        ValueRef::Time(_) => LaneKind::Time,
        ValueRef::TimeTz(_) => LaneKind::TimeTz,
        ValueRef::Timestamp(stamp) if leap_second(stamp.finite()) => LaneKind::Value,
        ValueRef::Timestamp(_) => LaneKind::Timestamp,
        ValueRef::TimestampTz(stamp) if leap_second(stamp.finite().map(OffsetTimestamp::utc).as_ref()) => {
            LaneKind::Value
        }
        ValueRef::TimestampTz(_) => LaneKind::TimestampTz,
        ValueRef::Interval(_) => LaneKind::Interval,
        ValueRef::Text(_) => LaneKind::Text,
        // Text a driver names JSON, a decimal or a wide integer but that does not read as one is kept as the text it is.
        ValueRef::Json(text) if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() => LaneKind::Text,
        ValueRef::Json(_) => LaneKind::Json,
        ValueRef::Bytes(_) => LaneKind::Bytes,
        ValueRef::Decimal(text) if SqlDecimal::from_str(text).is_err() => LaneKind::Text,
        ValueRef::Decimal(_) => LaneKind::Decimal,
        ValueRef::WideInt(text) if WideInteger::from_str(text).is_err() => LaneKind::Text,
        ValueRef::WideInt(_) => LaneKind::WideInt,
        ValueRef::Value(value) => return owned_kind(value),
    })
}

fn owned_kind(value: &Value) -> Option<LaneKind> {
    match value {
        Value::Json(_) => Some(LaneKind::Json),
        Value::Decimal(_) => Some(LaneKind::Decimal),
        Value::WideInt(_) => Some(LaneKind::WideInt),
        Value::Bits(_) | Value::Array(_) | Value::Other(_) | Value::Undecodable(_) => Some(LaneKind::Value),
        other => ref_kind(&ValueRef::from(other)),
    }
}

// Chrono keeps a leap second as nanos past one billion, which a microsecond count cannot hold.
fn leap_second(stamp: Option<&NaiveDateTime>) -> bool {
    stamp.is_some_and(|stamp| stamp.nanosecond() >= 1_000_000_000)
}

// Microseconds from the Unix epoch, the i64 limits for infinity; `sub` holds nanos below a microsecond, one per stamp,
// once any stamp has them.
#[derive(Debug, Clone, Default)]
pub(super) struct Stamps {
    micros: Vec<i64>,
    sub: Option<Vec<u16>>,
}

impl Stamps {
    fn push(&mut self, stamp: Temporal<&NaiveDateTime>) {
        let (micros, sub) = match stamp {
            Temporal::Finite(stamp) => (
                stamp.and_utc().timestamp_micros(),
                u16::try_from(stamp.nanosecond() % 1_000).unwrap_or(0),
            ),
            Temporal::Infinity => (i64::MAX, 0),
            Temporal::NegInfinity => (i64::MIN, 0),
        };
        if sub != 0 && self.sub.is_none() {
            self.sub = Some(vec![0; self.micros.len()]);
        }
        self.micros.push(micros);
        if let Some(subs) = &mut self.sub {
            subs.push(sub);
        }
    }

    fn push_default(&mut self) {
        self.micros.push(0);
        if let Some(subs) = &mut self.sub {
            subs.push(0);
        }
    }

    pub(super) fn micros(&self, index: usize) -> i64 {
        self.micros.get(index).copied().unwrap_or(0)
    }

    fn get(&self, index: usize) -> Temporal<NaiveDateTime> {
        let sub = self.sub.as_ref().and_then(|subs| subs.get(index)).copied().unwrap_or(0);
        match self.micros(index) {
            i64::MAX => Temporal::Infinity,
            i64::MIN => Temporal::NegInfinity,
            // Every count a stamp was written as reads back; one past chrono's range still orders past every other.
            micros => DateTime::from_timestamp_micros(micros)
                .and_then(|stamp| {
                    stamp
                        .naive_utc()
                        .checked_add_signed(TimeDelta::nanoseconds(i64::from(sub)))
                })
                .map_or(
                    if micros < 0 {
                        Temporal::NegInfinity
                    } else {
                        Temporal::Infinity
                    },
                    Temporal::Finite,
                ),
        }
    }

    fn len(&self) -> usize {
        self.micros.len()
    }

    fn width(&self) -> usize {
        size_of::<i64>() + self.sub.as_ref().map_or(0, |_| size_of::<u16>())
    }

    fn truncate(&mut self, len: usize) {
        self.micros.truncate(len);
        if let Some(subs) = &mut self.sub {
            subs.truncate(len);
        }
    }

    fn extend(&mut self, other: &Stamps) {
        if other.sub.is_some() && self.sub.is_none() {
            self.sub = Some(vec![0; self.micros.len()]);
        }
        self.micros.extend_from_slice(&other.micros);
        if let Some(subs) = &mut self.sub {
            match &other.sub {
                Some(more) => subs.extend_from_slice(more),
                None => subs.resize(self.micros.len(), 0),
            }
        }
    }

    fn shrink_to_fit(&mut self) {
        self.micros.shrink_to_fit();
        if let Some(subs) = &mut self.sub {
            subs.shrink_to_fit();
        }
    }
}

// Offsets are u32, so one lane holds at most 4 GiB; a cell that would pass that goes into a `Value` lane.
#[derive(Debug, Clone, Default)]
pub(super) struct Var {
    ends: Vec<u32>,
    bytes: Vec<u8>,
}

impl Var {
    fn push(&mut self, bytes: &[u8]) -> bool {
        let Some(end) = u32::try_from(self.bytes.len() + bytes.len()).ok() else {
            return false;
        };
        self.bytes.extend_from_slice(bytes);
        self.ends.push(end);
        true
    }

    fn push_display(&mut self, value: &dyn std::fmt::Display) -> bool {
        let start = self.bytes.len();
        let _ = write!(self.bytes, "{value}");
        match u32::try_from(self.bytes.len()) {
            Ok(end) => {
                self.ends.push(end);
                true
            }
            Err(_) => {
                self.bytes.truncate(start);
                false
            }
        }
    }

    fn push_default(&mut self) {
        self.ends.push(self.end());
    }

    fn end(&self) -> u32 {
        self.ends.last().copied().unwrap_or(0)
    }

    fn start(&self, index: usize) -> usize {
        match index {
            0 => 0,
            index => self.ends.get(index - 1).map_or(0, |end| *end as usize),
        }
    }

    pub(super) fn get(&self, index: usize) -> &[u8] {
        let end = self.ends.get(index).map_or(0, |end| *end as usize);
        self.bytes.get(self.start(index)..end).unwrap_or_default()
    }

    fn text(&self, index: usize) -> &str {
        // Only text was written into a text lane.
        std::str::from_utf8(self.get(index)).unwrap_or_default()
    }

    fn truncate(&mut self, len: usize) {
        self.ends.truncate(len);
        self.bytes.truncate(self.end() as usize);
    }

    fn fits(&self, other: &Var) -> bool {
        u32::try_from(self.bytes.len() + other.bytes.len()).is_ok()
    }

    fn extend(&mut self, other: &Var) {
        let base = self.end();
        self.bytes.extend_from_slice(&other.bytes);
        self.ends.extend(other.ends.iter().map(|end| end + base));
    }

    pub(super) fn heap(&self) -> usize {
        self.bytes.len()
    }

    fn shrink_to_fit(&mut self) {
        self.ends.shrink_to_fit();
        self.bytes.shrink_to_fit();
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Values {
    values: Vec<Value>,
    retained: u64,
}

impl Values {
    fn push(&mut self, value: Value) {
        self.retained += value.retained_bytes() as u64;
        self.values.push(value);
    }

    fn truncate(&mut self, len: usize) {
        for value in self.values.drain(len.min(self.values.len())..) {
            self.retained -= value.retained_bytes() as u64;
        }
    }

    fn extend(&mut self, other: &Values) {
        self.values.extend(other.values.iter().cloned());
        self.retained += other.retained;
    }

    pub(super) fn take(&mut self, index: usize) -> Value {
        self.values
            .get_mut(index)
            .map_or(Value::Null, |value| std::mem::replace(value, Value::Null))
    }
}

#[derive(Debug, Clone)]
pub(super) enum Lane {
    Bool(Vec<bool>),
    Int32(Vec<i32>),
    Int(Vec<i64>),
    UInt(Vec<u64>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
    Uuid(Vec<uuid::Uuid>),
    // Days from 1970-01-01, the i32 limits for infinity.
    Date(Vec<i32>),
    Time(Vec<SqlTime>),
    TimeTz(Vec<TimeWithOffset>),
    Timestamp(Stamps),
    // The instant in UTC, and the offset it was written at in seconds east.
    TimestampTz(Stamps, Vec<i32>),
    Interval(Vec<SqlInterval>),
    Text(Var),
    Json(Var),
    Bytes(Var),
    // The text `Display` writes, which reads back as the same value.
    Decimal(Var),
    WideInt(Var),
    Value(Values),
}

macro_rules! each_lane {
    ($lane:expr, $vec:ident => $on_vec:expr, $stamps:ident => $on_stamps:expr, ($tz:ident, $offsets:ident) => $on_tz:expr, $var:ident => $on_var:expr, $values:ident => $on_values:expr) => {
        match $lane {
            Lane::Bool($vec) => $on_vec,
            Lane::Int32($vec) => $on_vec,
            Lane::Int($vec) => $on_vec,
            Lane::UInt($vec) => $on_vec,
            Lane::Float32($vec) => $on_vec,
            Lane::Float64($vec) => $on_vec,
            Lane::Uuid($vec) => $on_vec,
            Lane::Date($vec) => $on_vec,
            Lane::Time($vec) => $on_vec,
            Lane::TimeTz($vec) => $on_vec,
            Lane::Interval($vec) => $on_vec,
            Lane::Timestamp($stamps) => $on_stamps,
            Lane::TimestampTz($tz, $offsets) => $on_tz,
            Lane::Text($var) | Lane::Json($var) | Lane::Bytes($var) | Lane::Decimal($var) | Lane::WideInt($var) => {
                $on_var
            }
            Lane::Value($values) => $on_values,
        }
    };
}

impl Lane {
    pub(super) fn new(kind: LaneKind) -> Self {
        match kind {
            LaneKind::Bool => Self::Bool(Vec::new()),
            LaneKind::Int32 => Self::Int32(Vec::new()),
            LaneKind::Int => Self::Int(Vec::new()),
            LaneKind::UInt => Self::UInt(Vec::new()),
            LaneKind::Float32 => Self::Float32(Vec::new()),
            LaneKind::Float64 => Self::Float64(Vec::new()),
            LaneKind::Uuid => Self::Uuid(Vec::new()),
            LaneKind::Date => Self::Date(Vec::new()),
            LaneKind::Time => Self::Time(Vec::new()),
            LaneKind::TimeTz => Self::TimeTz(Vec::new()),
            LaneKind::Timestamp => Self::Timestamp(Stamps::default()),
            LaneKind::TimestampTz => Self::TimestampTz(Stamps::default(), Vec::new()),
            LaneKind::Interval => Self::Interval(Vec::new()),
            LaneKind::Text => Self::Text(Var::default()),
            LaneKind::Json => Self::Json(Var::default()),
            LaneKind::Bytes => Self::Bytes(Var::default()),
            LaneKind::Decimal => Self::Decimal(Var::default()),
            LaneKind::WideInt => Self::WideInt(Var::default()),
            LaneKind::Value => Self::Value(Values::default()),
        }
    }

    pub(super) fn kind(&self) -> LaneKind {
        match self {
            Self::Bool(_) => LaneKind::Bool,
            Self::Int32(_) => LaneKind::Int32,
            Self::Int(_) => LaneKind::Int,
            Self::UInt(_) => LaneKind::UInt,
            Self::Float32(_) => LaneKind::Float32,
            Self::Float64(_) => LaneKind::Float64,
            Self::Uuid(_) => LaneKind::Uuid,
            Self::Date(_) => LaneKind::Date,
            Self::Time(_) => LaneKind::Time,
            Self::TimeTz(_) => LaneKind::TimeTz,
            Self::Timestamp(_) => LaneKind::Timestamp,
            Self::TimestampTz(..) => LaneKind::TimestampTz,
            Self::Interval(_) => LaneKind::Interval,
            Self::Text(_) => LaneKind::Text,
            Self::Json(_) => LaneKind::Json,
            Self::Bytes(_) => LaneKind::Bytes,
            Self::Decimal(_) => LaneKind::Decimal,
            Self::WideInt(_) => LaneKind::WideInt,
            Self::Value(_) => LaneKind::Value,
        }
    }

    pub(super) fn len(&self) -> usize {
        each_lane!(self,
            vec => vec.len(),
            stamps => stamps.len(),
            (stamps, _offsets) => stamps.len(),
            var => var.ends.len(),
            values => values.values.len())
    }

    // The bytes one cell keeps in this lane, as the byte limit charges them.
    pub(super) fn cell_bytes(&self, index: usize) -> u64 {
        let bytes = match self {
            Self::Text(var) | Self::Json(var) | Self::Bytes(var) | Self::Decimal(var) | Self::WideInt(var) => {
                size_of::<u32>() + var.get(index).len()
            }
            Self::Value(values) => values.values.get(index).map_or(0, Value::retained_bytes),
            other => other.width(),
        };
        bytes as u64
    }

    pub(super) fn bytes(&self) -> u64 {
        let bytes = match self {
            Self::Text(var) | Self::Json(var) | Self::Bytes(var) | Self::Decimal(var) | Self::WideInt(var) => {
                var.ends.len() * size_of::<u32>() + var.heap()
            }
            Self::Value(values) => return values.retained,
            other => other.len() * other.width(),
        };
        bytes as u64
    }

    fn width(&self) -> usize {
        match self {
            Self::Bool(_) => size_of::<bool>(),
            Self::Int32(_) | Self::Float32(_) | Self::Date(_) => 4,
            Self::Int(_) | Self::UInt(_) | Self::Float64(_) => 8,
            Self::Uuid(_) | Self::Interval(_) => 16,
            Self::Time(_) => size_of::<SqlTime>(),
            Self::TimeTz(_) => size_of::<TimeWithOffset>(),
            Self::Timestamp(stamps) => stamps.width(),
            Self::TimestampTz(stamps, _) => stamps.width() + size_of::<i32>(),
            Self::Text(_) | Self::Json(_) | Self::Bytes(_) | Self::Decimal(_) | Self::WideInt(_) => size_of::<u32>(),
            Self::Value(_) => size_of::<Value>(),
        }
    }

    // A slot for a null, so a lane of one column keeps one entry per row.
    pub(super) fn push_default(&mut self) {
        match self {
            Self::Bool(vec) => vec.push(false),
            Self::Int32(vec) => vec.push(0),
            Self::Int(vec) => vec.push(0),
            Self::UInt(vec) => vec.push(0),
            Self::Float32(vec) => vec.push(0.0),
            Self::Float64(vec) => vec.push(0.0),
            Self::Uuid(vec) => vec.push(uuid::Uuid::nil()),
            Self::Date(vec) => vec.push(0),
            Self::Time(vec) => vec.push(SqlTime::from_time_of_day(chrono::NaiveTime::MIN)),
            Self::TimeTz(vec) => vec.push(TimeWithOffset {
                time: SqlTime::from_time_of_day(chrono::NaiveTime::MIN),
                offset: Utc.fix(),
            }),
            Self::Timestamp(stamps) => stamps.push_default(),
            Self::TimestampTz(stamps, offsets) => {
                stamps.push_default();
                offsets.push(0);
            }
            Self::Interval(vec) => vec.push(SqlInterval {
                months: 0,
                days: 0,
                microseconds: 0,
            }),
            Self::Text(var) | Self::Json(var) | Self::Bytes(var) | Self::Decimal(var) | Self::WideInt(var) => {
                var.push_default();
            }
            Self::Value(values) => values.push(Value::Null),
        }
    }

    // Hands the cell back when this lane cannot hold it: another kind, or text past what u32 offsets reach.
    pub(super) fn push<'a>(&mut self, cell: Incoming<'a>) -> Result<(), Incoming<'a>> {
        if let Self::Value(values) = self {
            values.push(cell.into_value());
            return Ok(());
        }
        let Incoming::Ref(value) = cell else {
            return self.push_owned(cell);
        };
        let pushed = match (&mut *self, value) {
            (Self::Bool(vec), ValueRef::Bool(flag)) => push(vec, flag),
            (Self::Int32(vec), ValueRef::Int32(number)) => push(vec, number),
            (Self::Int(vec), ValueRef::Int(number)) => push(vec, number),
            (Self::UInt(vec), ValueRef::UInt(number)) => push(vec, number),
            (Self::Float32(vec), ValueRef::Float32(number)) => push(vec, number),
            (Self::Float64(vec), ValueRef::Float64(number)) => push(vec, number),
            (Self::Uuid(vec), ValueRef::Uuid(uuid)) => push(vec, uuid),
            (Self::Date(vec), ValueRef::Date(date)) => push(vec, date_days(date)),
            (Self::Time(vec), ValueRef::Time(time)) => push(vec, time),
            (Self::TimeTz(vec), ValueRef::TimeTz(time)) => push(vec, time),
            (Self::Interval(vec), ValueRef::Interval(interval)) => push(vec, interval),
            (Self::Timestamp(stamps), ValueRef::Timestamp(stamp)) => {
                stamps.push(as_ref(&stamp));
                true
            }
            (Self::TimestampTz(stamps, offsets), ValueRef::TimestampTz(stamp)) => {
                let utc = map_temporal(&stamp, OffsetTimestamp::utc);
                stamps.push(as_ref(&utc));
                offsets.push(stamp.finite().map_or(0, |stamp| stamp.offset().local_minus_utc()));
                true
            }
            (
                Self::Text(var),
                ValueRef::Text(text) | ValueRef::Json(text) | ValueRef::Decimal(text) | ValueRef::WideInt(text),
            )
            | (Self::Json(var), ValueRef::Json(text)) => var.push(text.as_bytes()),
            (Self::Bytes(var), ValueRef::Bytes(bytes)) => var.push(bytes),
            (Self::Decimal(var), ValueRef::Decimal(text)) | (Self::WideInt(var), ValueRef::WideInt(text)) => {
                var.push(text.as_bytes())
            }
            (Self::Decimal(var), ValueRef::Value(Value::Decimal(decimal))) => var.push_display(decimal),
            (Self::WideInt(var), ValueRef::Value(Value::WideInt(wide))) => var.push_display(wide),
            _ => false,
        };
        if pushed { Ok(()) } else { Err(Incoming::Ref(value)) }
    }

    fn push_owned<'a>(&mut self, cell: Incoming<'a>) -> Result<(), Incoming<'a>> {
        let Incoming::Owned(value) = cell else {
            return Err(cell);
        };
        let pushed = match (&mut *self, &value) {
            (Self::Text(var), Value::Text(text)) => var.push(text.as_bytes()),
            (Self::Bytes(var), Value::Bytes(bytes)) => var.push(bytes),
            _ => self.push(Incoming::Ref(ValueRef::from(&value))).is_ok(),
        };
        if pushed { Ok(()) } else { Err(Incoming::Owned(value)) }
    }

    pub(super) fn get(&self, index: usize) -> ValueRef<'_> {
        match self {
            Self::Bool(vec) => vec.get(index).map_or(ValueRef::Null, |flag| ValueRef::Bool(*flag)),
            Self::Int32(vec) => vec.get(index).map_or(ValueRef::Null, |number| ValueRef::Int32(*number)),
            Self::Int(vec) => vec.get(index).map_or(ValueRef::Null, |number| ValueRef::Int(*number)),
            Self::UInt(vec) => vec.get(index).map_or(ValueRef::Null, |number| ValueRef::UInt(*number)),
            Self::Float32(vec) => vec
                .get(index)
                .map_or(ValueRef::Null, |number| ValueRef::Float32(*number)),
            Self::Float64(vec) => vec
                .get(index)
                .map_or(ValueRef::Null, |number| ValueRef::Float64(*number)),
            Self::Uuid(vec) => vec.get(index).map_or(ValueRef::Null, |uuid| ValueRef::Uuid(*uuid)),
            Self::Date(vec) => vec
                .get(index)
                .map_or(ValueRef::Null, |days| ValueRef::Date(days_date(*days))),
            Self::Time(vec) => vec.get(index).map_or(ValueRef::Null, |time| ValueRef::Time(*time)),
            Self::TimeTz(vec) => vec.get(index).map_or(ValueRef::Null, |time| ValueRef::TimeTz(*time)),
            Self::Interval(vec) => vec
                .get(index)
                .map_or(ValueRef::Null, |interval| ValueRef::Interval(*interval)),
            Self::Timestamp(stamps) => ValueRef::Timestamp(stamps.get(index)),
            Self::TimestampTz(stamps, offsets) => {
                let offset = offsets
                    .get(index)
                    .and_then(|seconds| FixedOffset::east_opt(*seconds))
                    .unwrap_or_else(|| Utc.fix());
                ValueRef::TimestampTz(map_temporal(&stamps.get(index), |utc| {
                    OffsetTimestamp::from_datetime(DateTime::from_naive_utc_and_offset(*utc, offset))
                }))
            }
            Self::Text(var) => ValueRef::Text(var.text(index)),
            Self::Json(var) => ValueRef::Json(var.text(index)),
            Self::Bytes(var) => ValueRef::Bytes(var.get(index)),
            Self::Decimal(var) => ValueRef::Decimal(var.text(index)),
            Self::WideInt(var) => ValueRef::WideInt(var.text(index)),
            Self::Value(values) => values.values.get(index).map_or(ValueRef::Null, ValueRef::Value),
        }
    }

    pub(super) fn values_mut(&mut self) -> Option<&mut Values> {
        match self {
            Self::Value(values) => Some(values),
            _ => None,
        }
    }

    pub(super) fn truncate(&mut self, len: usize) {
        each_lane!(self,
            vec => vec.truncate(len),
            stamps => stamps.truncate(len),
            (stamps, offsets) => {
                stamps.truncate(len);
                offsets.truncate(len);
            },
            var => var.truncate(len),
            values => values.truncate(len));
    }

    // Whether `other`, a lane of the same kind, can follow this one in one lane.
    pub(super) fn fits(&self, other: &Lane) -> bool {
        match (self, other) {
            (
                Self::Text(left) | Self::Json(left) | Self::Bytes(left) | Self::Decimal(left) | Self::WideInt(left),
                Self::Text(right)
                | Self::Json(right)
                | Self::Bytes(right)
                | Self::Decimal(right)
                | Self::WideInt(right),
            ) => self.kind() == other.kind() && left.fits(right),
            _ => self.kind() == other.kind(),
        }
    }

    // Callers check `fits` first; a lane of another kind is left out.
    pub(super) fn extend(&mut self, other: &Lane) {
        match (self, other) {
            (Self::Bool(left), Self::Bool(right)) => left.extend_from_slice(right),
            (Self::Int32(left), Self::Int32(right)) => left.extend_from_slice(right),
            (Self::Int(left), Self::Int(right)) => left.extend_from_slice(right),
            (Self::UInt(left), Self::UInt(right)) => left.extend_from_slice(right),
            (Self::Float32(left), Self::Float32(right)) => left.extend_from_slice(right),
            (Self::Float64(left), Self::Float64(right)) => left.extend_from_slice(right),
            (Self::Uuid(left), Self::Uuid(right)) => left.extend_from_slice(right),
            (Self::Date(left), Self::Date(right)) => left.extend_from_slice(right),
            (Self::Time(left), Self::Time(right)) => left.extend_from_slice(right),
            (Self::TimeTz(left), Self::TimeTz(right)) => left.extend_from_slice(right),
            (Self::Interval(left), Self::Interval(right)) => left.extend_from_slice(right),
            (Self::Timestamp(left), Self::Timestamp(right)) => left.extend(right),
            (Self::TimestampTz(left, left_offsets), Self::TimestampTz(right, right_offsets)) => {
                left.extend(right);
                left_offsets.extend_from_slice(right_offsets);
            }
            (Self::Text(left), Self::Text(right))
            | (Self::Json(left), Self::Json(right))
            | (Self::Bytes(left), Self::Bytes(right))
            | (Self::Decimal(left), Self::Decimal(right))
            | (Self::WideInt(left), Self::WideInt(right)) => left.extend(right),
            (Self::Value(left), Self::Value(right)) => left.extend(right),
            (left, right) => tracing::warn!(
                left = ?left.kind(),
                right = ?right.kind(),
                "a lane was joined with a lane of another kind"
            ),
        }
    }

    pub(super) fn shrink_to_fit(&mut self) {
        each_lane!(self,
            vec => vec.shrink_to_fit(),
            stamps => stamps.shrink_to_fit(),
            (stamps, offsets) => {
                stamps.shrink_to_fit();
                offsets.shrink_to_fit();
            },
            var => var.shrink_to_fit(),
            values => values.values.shrink_to_fit());
    }
}

fn push<T>(vec: &mut Vec<T>, value: T) -> bool {
    vec.push(value);
    true
}

fn as_ref<T>(value: &Temporal<T>) -> Temporal<&T> {
    match value {
        Temporal::Finite(value) => Temporal::Finite(value),
        Temporal::Infinity => Temporal::Infinity,
        Temporal::NegInfinity => Temporal::NegInfinity,
    }
}

fn map_temporal<T, U>(value: &Temporal<T>, map: impl FnOnce(&T) -> U) -> Temporal<U> {
    match value {
        Temporal::Finite(value) => Temporal::Finite(map(value)),
        Temporal::Infinity => Temporal::Infinity,
        Temporal::NegInfinity => Temporal::NegInfinity,
    }
}

fn epoch() -> NaiveDate {
    DateTime::UNIX_EPOCH.date_naive()
}

fn date_days(date: Temporal<NaiveDate>) -> i32 {
    match date {
        // Chrono's dates span about 191 million days, well inside an i32.
        Temporal::Finite(date) => i32::try_from(date.signed_duration_since(epoch()).num_days()).unwrap_or(0),
        Temporal::Infinity => i32::MAX,
        Temporal::NegInfinity => i32::MIN,
    }
}

fn days_date(days: i32) -> Temporal<NaiveDate> {
    match days {
        i32::MAX => Temporal::Infinity,
        i32::MIN => Temporal::NegInfinity,
        days => TimeDelta::try_days(i64::from(days))
            .and_then(|delta| epoch().checked_add_signed(delta))
            .map_or(
                if days < 0 {
                    Temporal::NegInfinity
                } else {
                    Temporal::Infinity
                },
                Temporal::Finite,
            ),
    }
}
