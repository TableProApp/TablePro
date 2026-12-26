use std::collections::HashMap;
use std::collections::hash_map::Entry;

use tablepro_core::meta::TableRef;
use tablepro_core::{CatalogBudget, DriverError, ForeignKeyCheck};

use crate::catalog::{FOREIGN_KEY_CHECK_SQL, FOREIGN_KEY_LIST_SQL, ListedKeyColumn, MAIN_SCHEMA, object_sql};
use crate::catalog_reader::{CatalogQuery, CatalogReader, first, integer, optional_text, text};
use crate::ddl::foreign_key_list_bytes;
use crate::foreign_key_verification::{
    BrokenKey, Renames, TableViolations, ViolatedKey, Violations, introduced, violation_error,
};
use crate::metadata::{declared_table_name, quote};
use crate::stored_text::stored_sql;

/// The check of a batch that runs with foreign keys off: what was broken
/// before it, held against what is broken after it.
pub struct ForeignKeyVerification<'a> {
    checks: &'a [ForeignKeyCheck],
    baseline: Violations,
    // Shared by the check before the batch and the one after it, which are held together.
    budget: CatalogBudget,
}

impl<'a> ForeignKeyVerification<'a> {
    pub async fn before(reader: &mut dyn CatalogReader, checks: &'a [ForeignKeyCheck]) -> Result<Self, DriverError> {
        let mut budget = CatalogBudget::default();
        let baseline = baseline(reader, checks, &mut budget).await?;
        Ok(Self {
            checks,
            baseline,
            budget,
        })
    }

    /// The error to roll the batch back with, when it broke a key.
    pub async fn broken_by_batch(
        &mut self,
        reader: &mut dyn CatalogReader,
    ) -> Result<Option<DriverError>, DriverError> {
        let after = violations_after(reader, self.checks, &mut self.budget).await?;
        let introduced = introduced(&self.baseline, &after, &mut self.budget)?;
        Ok((!introduced.is_empty()).then(|| violation_error(&introduced)))
    }
}

/// The violations already there, named as they will be after the batch.
async fn baseline(
    reader: &mut dyn CatalogReader,
    checks: &[ForeignKeyCheck],
    budget: &mut CatalogBudget,
) -> Result<Violations, DriverError> {
    let mut found = Violations::default();
    let mut renames = Renames::default();
    for check in checks {
        let Some(before) = &check.before else {
            continue;
        };
        found.extend(violations(&mut *reader, before, check.rowids_renumbered, budget).await?);
        renames.add(&before.name, &check.after.name, &check.renamed_columns);
    }
    Ok(renames.apply(found))
}

async fn violations_after(
    reader: &mut dyn CatalogReader,
    checks: &[ForeignKeyCheck],
    budget: &mut CatalogBudget,
) -> Result<Violations, DriverError> {
    let mut found = Violations::default();
    for check in checks {
        found.extend(violations(&mut *reader, &check.after, check.rowids_renumbered, budget).await?);
    }
    Ok(found)
}

/// `foreign_key_check` for one child table: the rows whose parent row
/// is missing. A rowid the batch changes names no row on the other side
/// of it, so it is left out and the rows compare by count.
async fn violations(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    rowids_renumbered: bool,
    budget: &mut CatalogBudget,
) -> Result<Violations, DriverError> {
    let schema = table
        .schema
        .as_deref()
        .filter(|schema| !schema.is_empty())
        .unwrap_or(MAIN_SCHEMA);
    let declared = declared_table_name(reader, &table.name, schema).await?;
    let mut found = TableViolations::new(declared.unwrap_or_else(|| table.name.clone()), budget)?;
    let keys = foreign_keys(&mut *reader, table, schema).await?;
    let mut positions: HashMap<i64, usize> = HashMap::new();
    let query = CatalogQuery::new(FOREIGN_KEY_CHECK_SQL).text(&table.name).text(schema);
    reader
        .read(query, &mut |row| {
            let fkid = integer(row, "fkid")?;
            let position = match positions.get(&fkid) {
                Some(position) => *position,
                None => {
                    let (parent, key) = keys.get(&fkid).cloned().unwrap_or_default();
                    let position = found.add_key(BrokenKey { parent, key }, budget)?;
                    positions.insert(fkid, position);
                    position
                }
            };
            let rowid = row.integer("rowid")?.filter(|_| !rowids_renumbered);
            found.add_row(position, rowid, budget)
        })
        .await?;
    let mut violations = Violations::default();
    violations.push(found);
    Ok(violations)
}

/// The table's foreign keys by the id `foreign_key_check` names them by.
async fn foreign_keys(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    schema: &str,
) -> Result<HashMap<i64, (String, ViolatedKey)>, DriverError> {
    let mut budget = CatalogBudget::default();
    let query = CatalogQuery::new(object_sql(&quote(schema))).text(&table.name);
    let create = first(reader, query, stored_sql).await?.flatten();
    budget.fits(create.map_or(0, |sql| foreign_key_list_bytes(&sql)))?;
    let query = CatalogQuery::new(FOREIGN_KEY_LIST_SQL).text(&table.name).text(schema);
    let mut keys: HashMap<i64, (String, Vec<ListedKeyColumn>)> = HashMap::new();
    reader
        .read(query, &mut |row| {
            let column = (
                integer(row, "seq")?,
                budget.keep(text(row, "from")?)?,
                budget.keep_optional(optional_text(row, "to")?)?,
            );
            match keys.entry(integer(row, "id")?) {
                Entry::Occupied(entry) => entry.into_mut().1.push(column),
                Entry::Vacant(entry) => {
                    entry.insert((budget.keep(text(row, "table")?)?, vec![column]));
                }
            }
            Ok(())
        })
        .await?;
    Ok(keys
        .into_iter()
        .map(|(id, (parent, mut columns))| {
            columns.sort_by_key(|(seq, _, _)| *seq);
            let mut key = ViolatedKey::default();
            for (_, from, to) in columns {
                key.columns.push(from);
                key.parent_columns.extend(to);
            }
            (id, (parent, key))
        })
        .collect())
}
