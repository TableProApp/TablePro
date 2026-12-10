// A result the host fills, for an app with no engine in the library: the macOS app opens a builder, feeds it the
// rows its plugin returns, and reads the set back through the window cursor (core ADR 0063). A column carries a
// `ValueKind` and a cell a typed value, so the store sorts and filters by value as the Linux and Windows core path
// does; a cell left as the server's text or bytes still converts once here. Feeding each engine's typed cells in (the
// plugin column-batch sink of #4523) is the adopters' follow-on; this is the typed boundary they fill.

use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, TimeDelta};
use tablepro_core::Value;
use tablepro_core::column::{
    BoolStorage, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TemporalZone,
    has_dynamic_storage,
};
use tablepro_core::value::{SqlDecimal, Temporal, WideInteger};

use crate::results::{ResultSet, ResultStore, ValueKind};

#[derive(Debug, Clone, uniffi::Record)]
pub struct HostColumn {
    pub name: String,
    // The engine's type name, shown as the column's type.
    pub type_name: String,
    // The value kind the host resolved. A kind with a typed cell (numbers, bool, date, timestamp) makes the column
    // sort and filter by value and show that kind; any other kind reads as the server's text, as before #4523.
    pub value_kind: ValueKind,
}

// One cell: a typed value the host decoded off the wire, or the server's text or bytes, or null. A wide integer or a
// decimal whose text does not parse stays text, so nothing shown changes.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum HostCell {
    Null,
    Text { text: String },
    Bytes { bytes: Vec<u8> },
    Bool { value: bool },
    Int { value: i64 },
    // MongoDB reads a 32-bit int apart from a long, so an edit writes it back as one.
    Int32 { value: i32 },
    UInt { value: u64 },
    WideInt { value: String },
    Float { value: f64 },
    Decimal { value: String },
    // Days from 1970-01-01, or the i64 limits for infinity.
    Date { days: i64 },
    // Microseconds from 1970-01-01 00:00 read as UTC, or the i64 limits for infinity.
    Timestamp { micros: i64 },
}

impl From<HostCell> for Value {
    fn from(cell: HostCell) -> Self {
        match cell {
            HostCell::Null => Value::Null,
            HostCell::Text { text } => Value::Text(text),
            HostCell::Bytes { bytes } => Value::Bytes(bytes),
            HostCell::Bool { value } => Value::Bool(value),
            HostCell::Int { value } => Value::Int(value),
            HostCell::Int32 { value } => Value::Int32(value),
            HostCell::UInt { value } => Value::UInt(value),
            HostCell::WideInt { value } => WideInteger::from_str(&value).map_or(Value::Text(value), Value::WideInt),
            HostCell::Float { value } => Value::Float64(value),
            HostCell::Decimal { value } => SqlDecimal::from_str(&value).map_or(Value::Text(value), Value::Decimal),
            HostCell::Date { days } => Value::Date(temporal_from_raw(days, |days| {
                DateTime::UNIX_EPOCH
                    .date_naive()
                    .checked_add_signed(TimeDelta::try_days(days)?)
            })),
            HostCell::Timestamp { micros } => Value::Timestamp(temporal_from_raw(micros, |micros| {
                Some(DateTime::from_timestamp_micros(micros)?.naive_utc())
            })),
        }
    }
}

// As `cell_view::from_raw` reads a temporal `raw` back: the i64 limits are infinity, and a value chrono cannot place
// still orders past every finite one on the side its sign points to.
fn temporal_from_raw<T>(raw: i64, finite: impl FnOnce(i64) -> Option<T>) -> Temporal<T> {
    match raw {
        i64::MAX => Temporal::Infinity,
        i64::MIN => Temporal::NegInfinity,
        raw => finite(raw).map_or(
            if raw < 0 {
                Temporal::NegInfinity
            } else {
                Temporal::Infinity
            },
            Temporal::Finite,
        ),
    }
}

// Fills one result set's store and hands back a `ResultSet` the host reads through a cursor. The store is internally
// synchronised, so every method takes `&self`; the host appends in bounded batches, so the boundary copy of one batch
// is all that is held twice.
#[derive(Debug, uniffi::Object)]
pub struct HostResultBuilder {
    index: u32,
    store: Arc<ResultStore>,
}

#[uniffi::export]
impl HostResultBuilder {
    #[uniffi::constructor]
    pub fn new(index: u32, columns: Vec<HostColumn>) -> Arc<Self> {
        Arc::new(Self {
            index,
            store: Arc::new(ResultStore::new(columns_of(columns))),
        })
    }

    // Columns the engine resolved after the first rows (a `SELECT *` the server widens); kept only while the set holds
    // the same count, as the store has it.
    pub fn resolve_columns(&self, columns: Vec<HostColumn>) {
        self.store.resolve_columns(columns_of(columns));
    }

    // Appends one batch of rows, row by row of cells, and returns the rows held after it.
    pub fn append(&self, rows: Vec<Vec<HostCell>>) -> u64 {
        self.store.append_rows(
            rows.into_iter()
                .map(|row| row.into_iter().map(Value::from).collect())
                .collect(),
        )
    }

    // Every row the set will hold is in. `cut` is true when the run dropped rows it held, by the driver or a limit.
    pub fn finish(&self, total_rows: Option<u64>, cut: bool) {
        self.store.finish_cut(total_rows, cut);
    }

    // The rows held now, in arrival order; read it through `open_cursor` or sort it with `sorted`.
    pub fn set(&self) -> Arc<ResultSet> {
        Arc::new(ResultSet::new(self.index, self.store.clone()))
    }

    // The bytes the store keeps for the set, for the host's off-screen budget (#4556).
    pub fn held_bytes(&self) -> u64 {
        self.store.held_bytes()
    }

    // Opens a column-batch sink over this store, for a driver that writes each cell straight in (the #4523 sink). The
    // address is freed with `tablepro_batch_sink_free` after `end_batch` and before `finish`. `row_cap` is the most
    // rows the read may hold, or 0 for no cap; the sink's `end_row`/`end_batch` return Stop once it is reached.
    pub fn open_batch_sink(&self, row_cap: u64) -> u64 {
        let width = self.store.columns().len();
        let sink = Box::into_raw(Box::new(crate::batch_sink::TpBatchSink::new(
            self.store.clone(),
            width,
            row_cap,
        )));
        sink.expose_provenance() as u64
    }
}

fn columns_of(columns: Vec<HostColumn>) -> Arc<[ResultColumn]> {
    columns
        .into_iter()
        .map(|column| ResultColumn::new(column.name, column_type(column.type_name, column.value_kind)))
        .collect()
}

// A typed `ColumnType` for a kind the host carries typed cells for, built the way a driver builds a result column
// (`has_dynamic_storage`, `ReadForm::Native`), so the store sorts and filters by value and the header shows the kind.
// Any other kind reads as the server's text, as before #4523.
fn column_type(type_name: String, value_kind: ValueKind) -> ColumnType {
    let Some(kind) = column_kind(value_kind) else {
        return ColumnType::untyped_text(type_name);
    };
    ColumnType {
        name: type_name,
        dynamic_storage: has_dynamic_storage(&kind),
        read_form: ReadForm::Native,
        catalog: None,
        kind,
    }
}

// The representative `ColumnKind` for a value kind the host declared. Only the kinds with a typed `HostCell` are
// placed; the widths and precisions the host lost do not change sort or display, since each cell carries its own
// value. `None` leaves the column reading as the server's text.
fn column_kind(value_kind: ValueKind) -> Option<ColumnKind> {
    Some(match value_kind {
        ValueKind::Bool => ColumnKind::Bool(BoolStorage::Native),
        ValueKind::Integer => integer(true),
        ValueKind::UnsignedInteger => integer(false),
        ValueKind::WideInteger => ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W128,
            signed: true,
        }),
        ValueKind::Float => ColumnKind::Float(FloatWidth::F64),
        ValueKind::Decimal => ColumnKind::Decimal {
            precision: None,
            scale: None,
        },
        ValueKind::Date => ColumnKind::Date,
        ValueKind::Timestamp => ColumnKind::Timestamp {
            fractional_digits: None,
            zone: TemporalZone::Naive,
        },
        _ => return None,
    })
}

fn integer(signed: bool) -> ColumnKind {
    ColumnKind::Integer(IntegerKind {
        width: IntegerWidth::W64,
        signed,
    })
}

// The `ValueKind` a window's `column_kinds`/`cell_kinds` byte names, so the Swift reader never copies the 0..22 map.
#[uniffi::export]
pub fn value_kind_from_byte(byte: u8) -> ValueKind {
    ValueKind::from_byte(byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Vec<HostColumn> {
        vec![
            HostColumn {
                name: "id".to_owned(),
                type_name: "int".to_owned(),
                value_kind: ValueKind::Other,
            },
            HostColumn {
                name: "note".to_owned(),
                type_name: "text".to_owned(),
                value_kind: ValueKind::Other,
            },
        ]
    }

    fn typed(value_kind: ValueKind) -> Vec<HostColumn> {
        vec![HostColumn {
            name: "c".to_owned(),
            type_name: "t".to_owned(),
            value_kind,
        }]
    }

    async fn sorted_text(builder: &HostResultBuilder, ascending: bool) -> Vec<Option<String>> {
        let set = builder.set().sorted(0, ascending, None).await.unwrap();
        (0..set.row_count()).map(|row| set.cell_text(row, 0).unwrap()).collect()
    }

    fn rows() -> Vec<Vec<HostCell>> {
        vec![
            vec![
                HostCell::Text { text: "1".to_owned() },
                HostCell::Text {
                    text: "first".to_owned(),
                },
            ],
            vec![HostCell::Text { text: "2".to_owned() }, HostCell::Null],
            vec![
                HostCell::Text { text: "3".to_owned() },
                HostCell::Bytes {
                    bytes: vec![0xca, 0xfe],
                },
            ],
        ]
    }

    #[test]
    fn a_built_set_reads_back_its_cells_as_text_null_and_hex() {
        let builder = HostResultBuilder::new(0, columns());

        assert_eq!(builder.append(rows()), 3);
        builder.finish(Some(3), false);
        let set = builder.set();

        assert_eq!(set.index(), 0);
        assert_eq!(set.row_count(), 3);
        assert!(set.is_finished());
        assert_eq!(set.cell_text(0, 1).unwrap().as_deref(), Some("first"));
        assert_eq!(set.cell_text(1, 1).unwrap(), None);
        assert_eq!(set.cell_text(2, 1).unwrap().as_deref(), Some("0xcafe"));
    }

    #[test]
    fn columns_show_their_type_name_and_read_as_server_text() {
        let builder = HostResultBuilder::new(0, columns());

        let set = builder.set();
        let columns = set.columns();

        assert_eq!(columns.len(), 2);
        assert_eq!(columns[0].name, "id");
        assert_eq!(columns[0].type_name, "int");
        assert_eq!(columns[0].value_kind, ValueKind::Other);
    }

    #[test]
    fn append_streams_in_batches_without_a_cap() {
        let builder = HostResultBuilder::new(
            0,
            vec![HostColumn {
                name: "n".to_owned(),
                type_name: "int".to_owned(),
                value_kind: ValueKind::Other,
            }],
        );

        for start in 0..3 {
            let batch: Vec<Vec<HostCell>> = (0..100)
                .map(|row| {
                    vec![HostCell::Text {
                        text: (start * 100 + row).to_string(),
                    }]
                })
                .collect();
            builder.append(batch);
        }
        builder.finish(None, false);
        let set = builder.set();

        assert_eq!(set.row_count(), 300);
        assert_eq!(set.cell_text(299, 0).unwrap().as_deref(), Some("299"));
    }

    #[test]
    fn value_kind_from_byte_maps_the_window_bytes() {
        assert_eq!(value_kind_from_byte(0), ValueKind::Other);
        assert_eq!(value_kind_from_byte(7), ValueKind::Text);
        assert_eq!(value_kind_from_byte(22), ValueKind::Undecodable);
        assert_eq!(value_kind_from_byte(200), ValueKind::Other);
    }

    // A text column would order these by `natural_text_order`, which reads `-10` as greater than `-5`.
    #[tokio::test]
    async fn a_typed_integer_column_orders_by_value_not_by_text() {
        let builder = HostResultBuilder::new(0, typed(ValueKind::Integer));
        builder.append(
            [3, -5, -10, 100]
                .into_iter()
                .map(|value| vec![HostCell::Int { value }])
                .collect(),
        );
        builder.finish(Some(4), false);

        let ascending = vec![s("-10"), s("-5"), s("3"), s("100")];
        assert_eq!(sorted_text(&builder, true).await, ascending);
        assert_eq!(
            sorted_text(&builder, false).await,
            ascending.into_iter().rev().collect::<Vec<_>>()
        );
    }

    // `natural_text_order` reads `1.5` as less than `1.25`; the numeric order is the other way, and the server text is
    // kept exactly (no padding).
    #[tokio::test]
    async fn a_typed_decimal_column_orders_numerically_and_keeps_its_text() {
        let builder = HostResultBuilder::new(0, typed(ValueKind::Decimal));
        builder.append(
            ["1.5", "1.25", "-10"]
                .into_iter()
                .map(|text| vec![HostCell::Decimal { value: text.to_owned() }])
                .collect(),
        );
        builder.finish(Some(3), false);

        assert_eq!(sorted_text(&builder, true).await, vec![s("-10"), s("1.25"), s("1.5")]);
    }

    #[tokio::test]
    async fn a_typed_date_column_orders_by_instant() {
        let builder = HostResultBuilder::new(0, typed(ValueKind::Date));
        builder.append(
            [5, -3, 100]
                .into_iter()
                .map(|days| vec![HostCell::Date { days }])
                .collect(),
        );
        builder.finish(Some(3), false);

        assert_eq!(
            sorted_text(&builder, true).await,
            vec![s("1969-12-29"), s("1970-01-06"), s("1970-04-11")]
        );
    }

    #[test]
    fn a_column_shows_the_kind_the_host_resolved() {
        let kinds = [
            ValueKind::Bool,
            ValueKind::Integer,
            ValueKind::UnsignedInteger,
            ValueKind::WideInteger,
            ValueKind::Float,
            ValueKind::Decimal,
            ValueKind::Date,
            ValueKind::Timestamp,
        ];
        for kind in kinds {
            let set = HostResultBuilder::new(0, typed(kind)).set();
            assert_eq!(set.columns()[0].value_kind, kind, "{kind:?}");
        }
        // A kind with no typed cell keeps reading as the server's text.
        for kind in [ValueKind::Time, ValueKind::Text, ValueKind::Json] {
            let set = HostResultBuilder::new(0, typed(kind)).set();
            assert_eq!(set.columns()[0].value_kind, ValueKind::Other, "{kind:?}");
        }
    }

    #[test]
    fn a_wide_integer_past_i64_reads_back_and_an_unparsable_number_stays_text() {
        let builder = HostResultBuilder::new(0, typed(ValueKind::WideInteger));
        builder.append(vec![
            vec![HostCell::WideInt {
                value: "170141183460469231731687303715884105727".to_owned(),
            }],
            vec![HostCell::WideInt {
                value: "not a number".to_owned(),
            }],
        ]);
        builder.finish(Some(2), false);
        let set = builder.set();

        assert_eq!(
            set.cell_text(0, 0).unwrap().as_deref(),
            Some("170141183460469231731687303715884105727")
        );
        assert_eq!(set.cell_text(1, 0).unwrap().as_deref(), Some("not a number"));
    }

    #[test]
    fn the_i64_limits_are_infinity() {
        assert!(matches!(
            temporal_from_raw::<i32>(i64::MAX, |_| None),
            Temporal::Infinity
        ));
        assert!(matches!(
            temporal_from_raw::<i32>(i64::MIN, |_| None),
            Temporal::NegInfinity
        ));
        assert!(matches!(temporal_from_raw(0, Some), Temporal::Finite(0)));
    }

    fn s(text: &str) -> Option<String> {
        Some(text.to_owned())
    }
}
