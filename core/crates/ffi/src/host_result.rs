// A result the host fills, for an app with no engine in the library: the macOS app opens a builder, feeds it the
// rows its plugin returns, and reads the set back through the window cursor (core ADR 0063). The sink of #4523 adds a
// typed column entry per engine; until then a plugin's cells arrive as the server's text or bytes and convert once here.

use std::sync::Arc;

use tablepro_core::Value;
use tablepro_core::column::{ColumnType, ResultColumn};

use crate::results::{ResultSet, ResultStore, ValueKind};

#[derive(Debug, Clone, uniffi::Record)]
pub struct HostColumn {
    pub name: String,
    // The engine's type name, shown as the column's type. The store reads the cells as the server's text, so the kind
    // stays Other until the column-batch sink of #4523 carries a typed kind.
    pub type_name: String,
}

// One cell as a plugin's frozen `PluginCellValue` carries it: text already formatted by the engine, raw bytes, or null.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum HostCell {
    Null,
    Text { text: String },
    Bytes { bytes: Vec<u8> },
}

impl From<HostCell> for Value {
    fn from(cell: HostCell) -> Self {
        match cell {
            HostCell::Null => Value::Null,
            HostCell::Text { text } => Value::Text(text),
            HostCell::Bytes { bytes } => Value::Bytes(bytes),
        }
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
}

fn columns_of(columns: Vec<HostColumn>) -> Arc<[ResultColumn]> {
    columns
        .into_iter()
        .map(|column| ResultColumn::new(column.name, ColumnType::untyped_text(column.type_name)))
        .collect()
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
            },
            HostColumn {
                name: "note".to_owned(),
                type_name: "text".to_owned(),
            },
        ]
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
}
