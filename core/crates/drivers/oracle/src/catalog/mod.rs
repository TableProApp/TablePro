mod cells;
mod columns;
mod declared_type;
mod details;
mod dictionary;
mod indexes;
mod keys;
mod objects;
mod tables;

use tablepro_core::{DriverError, Value};

pub(crate) use cells::Cells;
pub(crate) use columns::{column_definitions, columns, schema_columns};
pub(crate) use declared_type::column_type;
pub(crate) use details::{partitions, routines, schema_summaries, table_summaries, triggers};
pub(crate) use dictionary::dictionary_sql;
#[cfg(test)]
pub(crate) use indexes::tests as index_rows;
pub(crate) use indexes::{TableIndex, indexes, table_indexes};
pub(crate) use keys::{foreign_keys, hides_parts_of, inbound_foreign_keys, schema_foreign_keys};
pub(crate) use objects::{
    SEQUENCE_COLUMNS, lists_every_table, object_definition, objects, schemas, sequence_statement, without_padding,
};
pub(crate) use tables::{row_identity, table_definition, table_estimate, table_info};

use crate::encode::text;
use crate::server::Relation;
use crate::session::Session;

// Every query names the owner and the table once each, in that order.
fn relation_rows(session: &Session<'_>, sql: &str, relation: &Relation) -> Result<Vec<Vec<Value>>, DriverError> {
    session.rows(sql, &[text(&relation.owner), text(&relation.name)])
}
