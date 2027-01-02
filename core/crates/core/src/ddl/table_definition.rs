use super::{
    BuildDdlError, ColumnDefinition, DdlDialect, InboundForeignKey, PrimaryKeyConstraint, TableOptions,
    TablePartitioning, TableSource, UnseenPart,
};
use crate::dump::comment_safe;
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, TableRef};

/// Everything a structure change needs to know about a table, read in
/// one call.
///
/// The structure tab plans DDL against this rather than against the
/// separate column, index and key lists, because a plan that restates
/// a column, rebuilds a table or renames a key needs all of them from
/// the same moment.
#[derive(Debug, Clone, PartialEq)]
pub struct TableDefinition {
    pub table: TableRef,
    pub columns: Vec<ColumnDefinition>,
    pub primary_key: Option<PrimaryKeyConstraint>,
    pub indexes: Vec<IndexInfo>,
    pub foreign_keys: Vec<ForeignKeyInfo>,
    pub inbound_foreign_keys: Vec<InboundForeignKey>,
    /// `None` where the engine cannot produce its own DDL for the table.
    pub source: Option<TableSource>,
    /// `None` where the engine keeps no options for the table, and for a
    /// view.
    pub options: Option<TableOptions>,
    pub partitioning: Option<TablePartitioning>,
    /// What the rest leaves out, because the login may not read it.
    pub unseen: Vec<UnseenPart>,
}

impl TableDefinition {
    pub fn column(&self, name: &str) -> Option<&ColumnDefinition> {
        self.columns.iter().find(|column| column.name() == name)
    }

    pub fn hides_filter(&self, index: &str) -> bool {
        let hidden = |part: &UnseenPart| matches!(part, UnseenPart::IndexFilter(name) if name == index);
        self.unseen.iter().any(hidden)
    }

    /// A `--` line per part of `unseen`, to write over the CREATE.
    pub fn unseen_notes(&self) -> String {
        let note = |part: &UnseenPart| match part {
            UnseenPart::ComputedColumn(name) => {
                format!("This login may not read the formula of column {name}, so it is an ordinary column here")
            }
            part => format!("Left out, because this login may not read it: {part}"),
        };
        self.unseen
            .iter()
            .map(|part| format!("-- {}\n", comment_safe(&note(part))))
            .collect()
    }

    /// The primary key's columns in key order, or in column order where
    /// the catalogue flags the columns and names no constraint.
    pub fn primary_key_columns(&self) -> Vec<&str> {
        match &self.primary_key {
            Some(key) => key.columns.iter().map(String::as_str).collect(),
            None => self
                .columns
                .iter()
                .filter(|column| column.info.primary_key)
                .map(ColumnDefinition::name)
                .collect(),
        }
    }

    /// The primary key, without a name where the catalogue gave none.
    pub fn effective_primary_key(&self) -> Option<PrimaryKeyConstraint> {
        self.primary_key.clone().or_else(|| {
            let columns: Vec<String> = self.primary_key_columns().into_iter().map(str::to_owned).collect();
            (!columns.is_empty()).then_some(PrimaryKeyConstraint { name: None, columns })
        })
    }
}

/// The CREATE statements of a table as a person reads them, which name
/// first what the login could not read. `None` for a table with no
/// columns, which has nothing to create.
pub fn table_script_text(ddl: &dyn DdlDialect, definition: &TableDefinition) -> Result<Option<String>, BuildDdlError> {
    if definition.columns.is_empty() {
        return Ok(None);
    }
    let script = ddl.create_table_script(definition)?;
    if script.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!("{}{}", definition.unseen_notes(), script.preview())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column::{CatalogType, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, ReadForm, SqlTypeExpr};
    use crate::ddl::{ColumnAttributes, IdentityStyle};

    fn column(name: &str) -> ColumnDefinition {
        ColumnDefinition::new(
            ColumnInfo {
                name: name.to_owned(),
                column_type: ColumnType {
                    name: "text".to_owned(),
                    kind: ColumnKind::Text {
                        length: crate::column::TextLength::Unbounded,
                    },
                    catalog: Some(CatalogType {
                        declaration: SqlTypeExpr::from_catalog_text("text"),
                        cast_target: SqlTypeExpr::from_catalog_text("text"),
                    }),
                    dynamic_storage: false,
                    read_form: ReadForm::Native,
                },
                nullable: true,
                primary_key: false,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default: ColumnDefault::None,
                comment: None,
            },
            ColumnAttributes::default(),
        )
    }

    #[test]
    fn a_column_is_found_by_its_exact_name() {
        let definition = TableDefinition {
            table: TableRef::unqualified("users"),
            columns: vec![column("email"), column("Email")],
            primary_key: None,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            inbound_foreign_keys: Vec::new(),
            source: None,
            options: None,
            partitioning: None,
            unseen: Vec::new(),
        };

        assert_eq!(definition.column("Email").map(ColumnDefinition::name), Some("Email"));
        assert!(definition.column("missing").is_none());
    }

    #[test]
    fn default_attributes_describe_a_plain_column() {
        let attributes = ColumnAttributes::default();

        assert_eq!(attributes.identity, IdentityStyle::None);
        assert!(attributes.generated.is_none());
        assert!(attributes.unmodeled.is_empty());
        assert!(!attributes.key_roles.sorting_key && !attributes.key_roles.partition_key);
    }
}
