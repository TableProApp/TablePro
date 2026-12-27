use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::ddl_sql::column_list;
use tablepro_core::ddl::{BuildDdlError, ColumnAlteration, ColumnAttributes, TableChanges, TableDefinition};
use tablepro_core::dialect::SqlDialect;

use super::column_definition::{column_comment, column_definition, default_keyword, default_sql, type_sql};
use super::constraints::{create_index, drop_index, foreign_key, is_generated_name};
use super::drop::ignoring;
use crate::dialect::{OracleDialect, quote};

const ALREADY_NOT_NULL: i32 = -1_442;
const ALREADY_NULL: i32 = -1_451;

pub(super) fn statements(
    dialect: &OracleDialect,
    original: &TableDefinition,
    changes: &TableChanges,
) -> Result<Vec<String>, BuildDdlError> {
    changes.check(dialect, original)?;
    let mut statements = Vec::new();
    if let Some(name) = &changes.renamed_table {
        statements.push(format!(
            "ALTER TABLE {} RENAME TO {}",
            dialect.qualify(&original.table),
            quote(name)
        ));
    }
    let table = changes.target(&original.table);
    let qualified = dialect.qualify(&table);
    let alter = |action: &str| format!("ALTER TABLE {qualified} {action}");

    let dropped_keys = changes.dropped_foreign_keys.iter();
    statements.extend(dropped_keys.map(|key| alter(&format!("DROP CONSTRAINT {}", quote(&key.name)))));
    let dropped_indexes = changes.dropped_indexes.iter();
    statements.extend(dropped_indexes.map(|index| drop_index(dialect, &table, index)));
    let old_key = changes.dropped_primary_key_name()?;
    statements.extend(old_key.map(|name| alter(&format!("DROP CONSTRAINT {}", quote(name)))));
    statements.extend(dropped_columns(changes).map(|names| alter(&format!("DROP ({names})"))));
    statements.extend(changes.ordered_renames(original).iter().map(|rename| {
        alter(&format!(
            "RENAME COLUMN {} TO {}",
            quote(&rename.from),
            quote(&rename.to)
        ))
    }));

    // DROP IDENTITY takes no other change beside it (ORA-43932).
    let unnumbered = changes
        .altered_columns
        .iter()
        .filter(|alteration| alteration.changed.auto_increment);
    statements.extend(unnumbered.map(|column| alter(&format!("MODIFY ({} DROP IDENTITY)", quote(&column.draft.name)))));
    let mut modified = Vec::new();
    for alteration in &changes.altered_columns {
        modified.extend(modification(dialect, alteration)?);
    }
    if !modified.is_empty() {
        statements.push(alter(&format!("MODIFY ({})", modified.join(", "))));
    }
    let released = changes.altered_columns.iter().filter(|column| loses_not_null(column));
    statements.extend(released.map(|column| {
        let name = quote(&column.draft.name);
        match column.draft.nullable {
            true => ignoring(&alter(&format!("MODIFY ({name} NULL)")), ALREADY_NULL),
            false => ignoring(&alter(&format!("MODIFY ({name} NOT NULL)")), ALREADY_NOT_NULL),
        }
    }));
    if !changes.added_columns.is_empty() {
        let added = changes
            .added_columns
            .iter()
            .map(|column| column_definition(dialect, column))
            .collect::<Result<Vec<_>, _>>()?;
        statements.push(alter(&format!("ADD ({})", added.join(", "))));
    }

    if let Some(change) = changes.primary_key.as_ref().filter(|change| !change.to.is_empty()) {
        let name = old_key
            .filter(|name| !is_generated_name(name))
            .map(|name| format!("CONSTRAINT {} ", quote(name)))
            .unwrap_or_default();
        statements.push(alter(&format!(
            "ADD {name}PRIMARY KEY ({})",
            column_list(dialect, &change.to)
        )));
    }
    let added_indexes = changes.added_indexes.iter();
    statements.extend(added_indexes.map(|index| create_index(dialect, &table, index)));
    let added_keys = changes.added_foreign_keys.iter();
    statements.extend(added_keys.map(|key| alter(&format!("ADD {}", foreign_key(dialect, &table, key)))));

    let commented = changes
        .altered_columns
        .iter()
        .filter(|alteration| alteration.changed.comment)
        .map(|alteration| &alteration.draft)
        .chain(
            changes
                .added_columns
                .iter()
                .filter(|column| column.comment_text().is_some()),
        );
    statements.extend(commented.map(|column| column_comment(dialect, &table, column)));
    Ok(statements)
}

// A virtual column goes before the ones it is computed from, which are held until it is gone (ORA-54031).
fn dropped_columns(changes: &TableChanges) -> impl Iterator<Item = String> {
    let names = |generated: bool| {
        changes
            .dropped_columns
            .iter()
            .filter(|column| column.attributes.generated.is_some() == generated)
            .map(|column| quote(column.name()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    [names(true), names(false)]
        .into_iter()
        .filter(|names| !names.is_empty())
}

// Only what changed: Oracle refuses NOT NULL on a column that has it, and leaves the rest as it was.
fn modification(dialect: &OracleDialect, alteration: &ColumnAlteration) -> Result<Option<String>, BuildDdlError> {
    let (draft, changed) = (&alteration.draft, alteration.changed);
    let mut parts = Vec::new();
    if changed.column_type {
        let resolved = draft.column_type.resolve(dialect, &draft.name)?;
        parts.push(type_sql(dialect, &draft.name, &resolved.sql)?);
    }
    if changed.default {
        let column_type = draft.column_type.column_type(dialect, &draft.name)?;
        // Oracle has no way to take a default away, and reads DEFAULT NULL as none.
        parts.push(match default_sql(dialect, &draft.name, &draft.default, &column_type)? {
            Some(default) => {
                let keyword = default_keyword(dialect, &draft.name, Some(stated(alteration)))?;
                format!("{keyword} {default}")
            }
            None => "DEFAULT NULL".to_owned(),
        });
    }
    if changed.nullability && !loses_not_null(alteration) {
        parts.push(if draft.nullable { "NULL" } else { "NOT NULL" }.to_owned());
    }
    Ok((!parts.is_empty()).then(|| format!("{} {}", quote(&draft.name), parts.join(" "))))
}

// What the draft asks for beyond its own fields, which is what the column has unless a caller put something else there.
fn stated(alteration: &ColumnAlteration) -> &ColumnAttributes {
    let original = alteration.draft.original.as_ref().unwrap_or(&alteration.original);
    &original.attributes
}

// A primary key, an identity and DEFAULT ON NULL make their column NOT NULL for as long as they last. The catalogue
// does not say whether the column was also declared so.
fn loses_not_null(alteration: &ColumnAlteration) -> bool {
    let leaves_key = alteration.original.info.primary_key;
    let takes_null = !alteration.original.attributes.unmodeled.is_empty()
        && (stated(alteration).unmodeled.is_empty() || alteration.draft.default == ColumnDefault::None);
    (leaves_key || alteration.changed.auto_increment || takes_null) && !alteration.draft.primary_key
}
