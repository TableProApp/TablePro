use std::collections::HashMap;

use super::SchemaDiffNote;
use crate::column::{ColumnDefault, ColumnType, SqlExpression, SqlTypeExpr};
use crate::ddl::{ColumnDefinition, DdlDialect, TableDefinition, TablePartitioning};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, IndexKey, TableRef};
use crate::sql_syntax::catalog_text::{moved_to_schema, with_names};

/// A table's name apart from the schema its side was listed from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct TableKey {
    pub(super) schema: Option<String>,
    pub(super) name: String,
}

impl TableKey {
    pub(super) fn of(table: &TableRef, listed: Option<&str>) -> Self {
        Self {
            schema: table
                .schema
                .clone()
                .filter(|schema| !schema.is_empty() && Some(schema.as_str()) != listed),
            name: table.name.clone(),
        }
    }

    pub(super) fn folded(&self) -> Self {
        Self {
            schema: self.schema.as_ref().map(|schema| schema.to_lowercase()),
            name: self.name.to_lowercase(),
        }
    }
}

/// What a source table and its columns are called on the target.
#[derive(Debug, Clone)]
pub(super) struct TargetNames {
    pub(super) table: TableRef,
    /// Only the columns whose name differs.
    pub(super) columns: HashMap<String, String>,
}

impl TargetNames {
    fn column(&self, name: &str) -> String {
        self.columns.get(name).cloned().unwrap_or_else(|| name.to_owned())
    }
}

/// Writes a source table the way the target would: in its schema, by its
/// names. What is left to compare is then a difference, and what is left
/// to run names nothing of the source.
pub(super) struct Restatement<'a> {
    pub(super) ddl: &'a dyn DdlDialect,
    pub(super) source_schema: Option<&'a str>,
    pub(super) target_schema: Option<&'a str>,
    pub(super) names: HashMap<TableKey, TargetNames>,
    /// The key a folded one stands for. Empty where case counts.
    pub(super) folded: HashMap<TableKey, TableKey>,
}

impl Restatement<'_> {
    pub(super) fn table(&self, source: &TableDefinition) -> (TableDefinition, Vec<SchemaDiffNote>) {
        let names = self.target_names(&source.table);
        let mut notes = Vec::new();
        let mut indexes = Vec::with_capacity(source.indexes.len());
        for index in &source.indexes {
            let restated = self.index(index, &names);
            match index.primary {
                true => indexes.push(restated),
                false => match self.ddl.restated_index(&names.table, &restated) {
                    Some(index) => indexes.push(index),
                    None => notes.push(SchemaDiffNote::IndexUnreadable(index.name.clone())),
                },
            }
        }
        let mut primary_key = source.primary_key.clone();
        for column in primary_key.iter_mut().flat_map(|key| &mut key.columns) {
            *column = names.column(column);
        }
        let restated = TableDefinition {
            table: names.table.clone(),
            columns: source
                .columns
                .iter()
                .map(|column| self.column(column, &names))
                .collect(),
            primary_key,
            indexes,
            foreign_keys: source
                .foreign_keys
                .iter()
                .map(|key| self.foreign_key(key, &source.table, &names))
                .collect(),
            // The keys that point at the source are not the target's.
            inbound_foreign_keys: Vec::new(),
            source: source.source.clone(),
            options: source.options.clone(),
            partitioning: source
                .partitioning
                .as_ref()
                .map(|split| self.partitioning(split, &names)),
            unseen: source.unseen.clone(),
        };
        (restated, notes)
    }

    pub(super) fn target_names(&self, table: &TableRef) -> TargetNames {
        let key = TableKey::of(table, self.source_schema);
        let known = self
            .names
            .get(&key)
            .or_else(|| self.names.get(self.folded.get(&key.folded())?));
        known.cloned().unwrap_or_else(|| TargetNames {
            table: TableRef::new(key.schema.or_else(|| self.target_schema.map(str::to_owned)), key.name),
            columns: HashMap::new(),
        })
    }

    fn column(&self, column: &ColumnDefinition, names: &TargetNames) -> ColumnDefinition {
        let mut restated = column.clone();
        restated.info.name = names.column(column.name());
        restated.info.column_type = self.column_type(&column.info.column_type);
        if let ColumnDefault::Expression(expression) = &column.info.default {
            restated.info.default = ColumnDefault::Expression(self.expression(expression, names));
        }
        let attributes = &mut restated.attributes;
        if let Some(generated) = &mut attributes.generated {
            generated.expression = self.expression(&generated.expression, names);
        }
        if let Some(check) = &mut attributes.check {
            *check = self.expression(check, names);
        }
        if let (Some(collation), Some((from, to))) = (&mut attributes.collation, self.move_between())
            && collation.schema.as_deref() == Some(from)
        {
            collation.schema = Some(to.to_owned());
        }
        restated
    }

    fn column_type(&self, column_type: &ColumnType) -> ColumnType {
        let mut restated = column_type.clone();
        if self.move_between().is_some() {
            restated.name = self.moved(&column_type.name);
            if let Some(catalog) = &mut restated.catalog {
                catalog.declaration = SqlTypeExpr::from_catalog_text(self.moved(catalog.declaration.as_sql()));
                catalog.cast_target = SqlTypeExpr::from_catalog_text(self.moved(catalog.cast_target.as_sql()));
            }
        }
        restated
    }

    fn index(&self, index: &IndexInfo, names: &TargetNames) -> IndexInfo {
        let sql = |sql: &String| self.sql(sql, names);
        IndexInfo {
            schema: index.schema.clone(),
            name: index.name.clone(),
            keys: index
                .keys
                .iter()
                .map(|key| match key {
                    IndexKey::Column { name, descending } => IndexKey::Column {
                        name: names.column(name),
                        descending: *descending,
                    },
                    IndexKey::Expression { sql: text, descending } => IndexKey::Expression {
                        sql: sql(text),
                        descending: *descending,
                    },
                })
                .collect(),
            unique: index.unique,
            primary: index.primary,
            predicate: index.predicate.as_ref().map(sql),
            definition: index.definition.as_ref().map(sql),
            constraint: index.constraint.as_ref().map(sql),
        }
    }

    fn foreign_key(&self, key: &ForeignKeyInfo, table: &TableRef, names: &TargetNames) -> ForeignKeyInfo {
        let referenced = self.target_names(&TableRef::new(
            key.ref_schema
                .clone()
                .filter(|schema| !schema.is_empty())
                .or_else(|| table.schema.clone()),
            key.ref_table.clone(),
        ));
        ForeignKeyInfo {
            columns: key.columns.iter().map(|column| names.column(column)).collect(),
            ref_columns: key.ref_columns.iter().map(|column| referenced.column(column)).collect(),
            ref_schema: referenced.table.schema,
            ref_table: referenced.table.name,
            ..key.clone()
        }
    }

    fn partitioning(&self, partitioning: &TablePartitioning, names: &TargetNames) -> TablePartitioning {
        let sql = |scheme: &String| self.sql(scheme, names);
        match partitioning {
            TablePartitioning::Parts { scheme } => TablePartitioning::Parts { scheme: sql(scheme) },
            TablePartitioning::Parent { scheme } => TablePartitioning::Parent { scheme: sql(scheme) },
            TablePartitioning::Partition { parent, bound, scheme } => TablePartitioning::Partition {
                parent: self.target_names(parent).table,
                bound: sql(bound),
                scheme: scheme.as_ref().map(sql),
            },
        }
    }

    fn expression(&self, expression: &SqlExpression, names: &TargetNames) -> SqlExpression {
        SqlExpression::from_catalog_text(self.sql(expression.as_sql(), names))
    }

    fn sql(&self, sql: &str, names: &TargetNames) -> String {
        let moved = self.moved(sql);
        if names.columns.is_empty() {
            return moved;
        }
        let dialect = self.ddl.sql_dialect();
        with_names(&moved, dialect.grammar(), |name| {
            names.columns.get(name).map(|name| dialect.quote_identifier(name))
        })
    }

    fn moved(&self, sql: &str) -> String {
        let dialect = self.ddl.sql_dialect();
        match self.move_between() {
            Some((from, to)) => moved_to_schema(sql, dialect.grammar(), from, &dialect.quote_identifier(to)),
            None => sql.to_owned(),
        }
    }

    fn move_between(&self) -> Option<(&str, &str)> {
        let (from, to) = (self.source_schema?, self.target_schema?);
        (from != to).then_some((from, to))
    }
}
