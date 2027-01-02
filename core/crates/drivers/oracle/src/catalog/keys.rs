use tablepro_core::ddl::{
    ForeignKeyDeferral, ForeignKeyDetails, ForeignKeyEnforcement, InboundForeignKey, ReferentialAction, UnseenPart,
};
use tablepro_core::meta::TableRef;
use tablepro_core::{DriverError, ForeignKeyInfo, TableForeignKeys, Value};

use super::{Cells, relation_rows};
use crate::encode::text;
use crate::server::Relation;
use crate::session::Session;

const FOREIGN_KEYS_SQL: &str = "SELECT f.constraint_name, fc.column_name, r.owner, r.table_name, rc.column_name, \
        f.delete_rule, f.deferrable, f.deferred, f.status, f.validated, f.generated, f.table_name \
    FROM sys.all_constraints f \
    JOIN sys.all_cons_columns fc ON fc.owner = f.owner AND fc.constraint_name = f.constraint_name \
    JOIN sys.all_constraints r ON r.owner = f.r_owner AND r.constraint_name = f.r_constraint_name \
    JOIN sys.all_cons_columns rc \
        ON rc.owner = r.owner AND rc.constraint_name = r.constraint_name AND rc.position = fc.position \
    WHERE f.constraint_type = 'R' AND f.owner = :1 {of_table} \
    ORDER BY f.table_name, f.constraint_name, fc.position";

// A key to a table the login can't see has no row of its parent's constraint to join.
const UNSEEN_KEYS_SQL: &str = "SELECT f.constraint_name FROM sys.all_constraints f \
    WHERE f.constraint_type = 'R' AND f.owner = :1 AND f.table_name = :2 \
        AND NOT EXISTS (SELECT 1 FROM sys.all_constraints r \
            WHERE r.owner = f.r_owner AND r.constraint_name = f.r_constraint_name)";

pub(crate) fn unseen_parts(session: &Session<'_>, relation: &Relation) -> Result<Vec<UnseenPart>, DriverError> {
    relation_rows(session, UNSEEN_KEYS_SQL, relation)?
        .iter()
        .map(|row| {
            Ok(UnseenPart::ForeignKey(
                Cells::new(row, "ALL_CONSTRAINTS").required_text(0)?,
            ))
        })
        .collect()
}

const INBOUND_FOREIGN_KEYS_SQL: &str = "SELECT f.constraint_name, f.owner, f.table_name, fc.column_name, rc.column_name \
    FROM sys.all_constraints r \
    JOIN sys.all_constraints f \
        ON f.constraint_type = 'R' AND f.r_owner = r.owner AND f.r_constraint_name = r.constraint_name \
    JOIN sys.all_cons_columns fc ON fc.owner = f.owner AND fc.constraint_name = f.constraint_name \
    JOIN sys.all_cons_columns rc \
        ON rc.owner = r.owner AND rc.constraint_name = r.constraint_name AND rc.position = fc.position \
    WHERE r.owner = :1 AND r.table_name = :2 AND r.constraint_type IN ('P', 'U') \
    ORDER BY f.owner, f.table_name, f.constraint_name, fc.position";

pub(crate) fn foreign_keys(session: &Session<'_>, relation: &Relation) -> Result<Vec<ForeignKeyInfo>, DriverError> {
    let sql = FOREIGN_KEYS_SQL.replace("{of_table}", "AND f.table_name = :2");
    let tables = by_table(&relation_rows(session, &sql, relation)?)?;
    Ok(tables.into_iter().flat_map(|table| table.foreign_keys).collect())
}

pub(crate) fn schema_foreign_keys(session: &Session<'_>, owner: &str) -> Result<Vec<TableForeignKeys>, DriverError> {
    by_table(&session.rows(&FOREIGN_KEYS_SQL.replace("{of_table}", ""), &[text(owner)])?)
}

fn by_table(rows: &[Vec<Value>]) -> Result<Vec<TableForeignKeys>, DriverError> {
    let mut tables: Vec<TableForeignKeys> = Vec::new();
    for row in rows {
        let cells = Cells::new(row, "ALL_CONSTRAINTS");
        let table = cells.required_text(11)?;
        match tables.last_mut() {
            Some(last) if last.table == table => add_column(&mut last.foreign_keys, &cells)?,
            _ => {
                let mut foreign_keys = Vec::new();
                add_column(&mut foreign_keys, &cells)?;
                tables.push(TableForeignKeys { table, foreign_keys });
            }
        }
    }
    Ok(tables)
}

fn add_column(keys: &mut Vec<ForeignKeyInfo>, cells: &Cells<'_>) -> Result<(), DriverError> {
    let name = cells.required_text(0)?;
    let column = cells.required_text(1)?;
    let referenced = cells.required_text(4)?;
    match keys.last_mut() {
        Some(key) if key.name == name => {
            key.columns.push(column);
            key.ref_columns.push(referenced);
        }
        _ => keys.push(ForeignKeyInfo {
            name,
            columns: vec![column],
            ref_schema: cells.text(2),
            ref_table: cells.required_text(3)?,
            ref_columns: vec![referenced],
            on_delete: match cells.text(5).as_deref() {
                Some("CASCADE") => Some(ReferentialAction::Cascade),
                Some("SET NULL") => Some(ReferentialAction::SetNull),
                Some("NO ACTION") => Some(ReferentialAction::NoAction),
                _ => None,
            },
            // Oracle has no ON UPDATE.
            on_update: None,
            details: details(cells),
        }),
    }
    Ok(())
}

fn details(cells: &Cells<'_>) -> ForeignKeyDetails {
    ForeignKeyDetails {
        unnamed: cells.is(10, "GENERATED NAME"),
        deferral: match (cells.is(6, "DEFERRABLE"), cells.is(7, "DEFERRED")) {
            (false, _) => ForeignKeyDeferral::NotDeferrable,
            (true, false) => ForeignKeyDeferral::InitiallyImmediate,
            (true, true) => ForeignKeyDeferral::InitiallyDeferred,
        },
        enforcement: match (cells.is(8, "DISABLED"), cells.is(9, "NOT VALIDATED")) {
            (true, _) => ForeignKeyEnforcement::Off,
            (false, true) => ForeignKeyEnforcement::Written,
            (false, false) => ForeignKeyEnforcement::Every,
        },
        ..ForeignKeyDetails::NONE
    }
}

pub(crate) fn inbound_foreign_keys(
    session: &Session<'_>,
    relation: &Relation,
) -> Result<Vec<InboundForeignKey>, DriverError> {
    let rows = relation_rows(session, INBOUND_FOREIGN_KEYS_SQL, relation)?;
    let mut keys: Vec<InboundForeignKey> = Vec::new();
    for row in &rows {
        let cells = Cells::new(row, "ALL_CONSTRAINTS");
        let name = cells.required_text(0)?;
        let table = TableRef::new(cells.text(1), cells.required_text(2)?);
        let column = cells.required_text(3)?;
        let referenced = cells.required_text(4)?;
        match keys.last_mut() {
            Some(key) if key.name == name && key.table == table => {
                key.columns.push(column);
                key.referenced_columns.push(referenced);
            }
            _ => keys.push(InboundForeignKey {
                // Oracle refuses a key between two types (ORA-02267).
                child_compares_alike: true,
                name,
                table,
                columns: vec![column],
                referenced_columns: vec![referenced],
            }),
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(table: &str, key: &str, column: &str, referenced: &str) -> Vec<Value> {
        [
            key,
            column,
            "SHOP",
            "PARENT",
            referenced,
            "CASCADE",
            "NOT DEFERRABLE",
            "IMMEDIATE",
            "ENABLED",
            "VALIDATED",
            "USER NAME",
            table,
        ]
        .map(|text| Value::Text(text.to_owned()))
        .to_vec()
    }

    #[test]
    fn a_schemas_keys_are_told_apart_by_table_and_name() {
        let rows = [
            row("LINES", "FK_ORDER", "ORDER_ID", "ID"),
            row("LINES", "FK_ORDER", "ORDER_YEAR", "YEAR"),
            row("LINES", "FK_ITEM", "ITEM_ID", "ID"),
            row("lines", "FK_ORDER", "ORDER_ID", "ID"),
        ];

        let tables = by_table(&rows).unwrap();

        let names: Vec<_> = tables
            .iter()
            .map(|table| (table.table.as_str(), table.foreign_keys.len()))
            .collect();
        assert_eq!(names, [("LINES", 2), ("lines", 1)]);
        assert_eq!(tables[0].foreign_keys[0].columns, ["ORDER_ID", "ORDER_YEAR"]);
        assert_eq!(tables[0].foreign_keys[0].ref_columns, ["ID", "YEAR"]);
        assert_eq!(tables[0].foreign_keys[0].on_delete, Some(ReferentialAction::Cascade));
    }
}
