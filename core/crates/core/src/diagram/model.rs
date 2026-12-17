use std::collections::{BTreeSet, HashMap};

use crate::meta::{IndexInfo, IndexKey, TableRef};
use crate::{ColumnInfo, ForeignKeyInfo};

// One table as a read brought it back, from one connection lease.
#[derive(Debug, Clone)]
pub struct TableRead {
    pub table: TableRef,
    pub columns: Vec<ColumnInfo>,
    pub foreign_keys: Vec<ForeignKeyInfo>,
    pub indexes: Vec<IndexInfo>,
}

// `tables` sorted by name, so the same schema always draws the same way.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchemaDiagram {
    pub tables: Vec<DiagramTable>,
    pub relations: Vec<DiagramRelation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiagramTable {
    pub table: TableRef,
    pub columns: Vec<DiagramColumn>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiagramColumn {
    pub name: String,
    pub type_name: String,
    pub primary_key: bool,
    pub foreign_key: bool,
    pub nullable: bool,
}

// `from` and `to` index `tables`. `optional`: a key column takes NULL. `unique`: the key columns hold the primary key
// or a unique index's, so at most one row points at each referenced row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramRelation {
    pub name: String,
    pub from: usize,
    pub from_columns: Vec<usize>,
    pub to: usize,
    pub to_columns: Vec<usize>,
    pub optional: bool,
    pub unique: bool,
}

impl SchemaDiagram {
    // A table with no column the login reads was dropped after the list was read. A key to a table outside the read is
    // not drawn, since the diagram shows one schema, but its column keeps its mark.
    pub fn build(mut reads: Vec<TableRead>) -> Self {
        reads.retain(|read| !read.columns.is_empty());
        reads.sort_by(|a, b| {
            a.table
                .name
                .cmp(&b.table.name)
                .then_with(|| a.table.schema.cmp(&b.table.schema))
        });
        let index: HashMap<&TableRef, usize> = reads.iter().enumerate().map(|(at, read)| (&read.table, at)).collect();
        let mut relations = Vec::new();
        for (from, read) in reads.iter().enumerate() {
            for key in &read.foreign_keys {
                let target = TableRef::new(
                    key.ref_schema.clone().or_else(|| read.table.schema.clone()),
                    key.ref_table.clone(),
                );
                let Some(&to) = index.get(&target) else {
                    continue;
                };
                let Some(referenced) = reads.get(to) else {
                    continue;
                };
                relations.push(DiagramRelation {
                    name: key.name.clone(),
                    from,
                    from_columns: positions(&read.columns, &key.columns),
                    to,
                    to_columns: positions(&referenced.columns, &key.ref_columns),
                    optional: key.columns.iter().any(|name| {
                        read.columns
                            .iter()
                            .any(|column| &column.name == name && column.nullable)
                    }),
                    unique: is_unique(read, &key.columns),
                });
            }
        }
        let tables = reads.into_iter().map(table_of).collect();
        Self { tables, relations }
    }

    // The tables `table` points at and the tables that point at it, each once, by name.
    pub fn neighbours(&self, table: usize) -> (Vec<&str>, Vec<&str>) {
        let names = |indexes: BTreeSet<usize>| -> Vec<&str> {
            let mut names: Vec<&str> = indexes
                .into_iter()
                .filter_map(|at| self.tables.get(at))
                .map(|found| found.table.name.as_str())
                .collect();
            names.sort_unstable();
            names
        };
        let references = self
            .relations
            .iter()
            .filter(|relation| relation.from == table && relation.to != table)
            .map(|relation| relation.to)
            .collect();
        let referenced_by = self
            .relations
            .iter()
            .filter(|relation| relation.to == table && relation.from != table)
            .map(|relation| relation.from)
            .collect();
        (names(references), names(referenced_by))
    }

    pub fn position_of(&self, table: &TableRef) -> Option<usize> {
        self.tables.iter().position(|found| &found.table == table)
    }

    // The (table, row) pairs of every key `table` holds or is pointed at by, at both ends.
    pub fn key_rows_of(&self, table: usize) -> BTreeSet<(usize, usize)> {
        self.relations
            .iter()
            .filter(|relation| relation.from == table || relation.to == table)
            .flat_map(|relation| {
                let from = relation.from_columns.iter().map(move |&row| (relation.from, row));
                let to = relation.to_columns.iter().map(move |&row| (relation.to, row));
                from.chain(to)
            })
            .collect()
    }
}

fn table_of(read: TableRead) -> DiagramTable {
    let keyed: BTreeSet<&str> = read
        .foreign_keys
        .iter()
        .flat_map(|key| key.columns.iter().map(String::as_str))
        .collect();
    let columns = read
        .columns
        .iter()
        .map(|column| DiagramColumn {
            name: column.name.clone(),
            type_name: column.column_type.name.clone(),
            primary_key: column.primary_key,
            foreign_key: keyed.contains(column.name.as_str()),
            nullable: column.nullable,
        })
        .collect();
    DiagramTable {
        table: read.table,
        columns,
    }
}

fn positions(columns: &[ColumnInfo], names: &[String]) -> Vec<usize> {
    names
        .iter()
        .filter_map(|name| columns.iter().position(|column| &column.name == name))
        .collect()
}

// No two rows can hold the same key when its columns take in the primary key, or the columns of a unique index that
// covers every row.
fn is_unique(read: &TableRead, key: &[String]) -> bool {
    let key: BTreeSet<&str> = key.iter().map(String::as_str).collect();
    if key.is_empty() {
        return false;
    }
    let primary: BTreeSet<&str> = read
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.as_str())
        .collect();
    if !primary.is_empty() && primary.is_subset(&key) {
        return true;
    }
    read.indexes.iter().any(|index| {
        if !index.unique || index.predicate.is_some() {
            return false;
        }
        let mut columns = BTreeSet::new();
        for part in &index.keys {
            match part {
                IndexKey::Column { name, .. } => {
                    columns.insert(name.as_str());
                }
                IndexKey::Expression { .. } => return false,
            }
        }
        !columns.is_empty() && columns.is_subset(&key)
    })
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
