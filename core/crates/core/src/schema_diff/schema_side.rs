use crate::ddl::TableDefinition;
use crate::meta::TableRef;

/// One side of a comparison, as it was read.
#[derive(Debug, Clone, Copy, Default)]
pub struct SchemaSide<'a> {
    /// The schema the tables were listed from, or the database on an
    /// engine whose databases are its schemas. `None` where the engine
    /// has neither.
    pub schema: Option<&'a str>,
    pub tables: &'a [TableDefinition],
    /// Tables that are there and could not be read. The other side's
    /// table of the same name is neither created nor dropped.
    pub unreadable: &'a [TableRef],
    /// Views, sequences and the like, which no table can share a name
    /// with.
    pub other_kinds: &'a [TableRef],
    /// Whether the side is known to hold no table the login cannot see.
    /// Without it, a table only the other side has is neither dropped
    /// nor created.
    pub complete: bool,
}

impl<'a> SchemaSide<'a> {
    /// The schema that says nothing about a table of this side: the one
    /// given, or the only one its tables name.
    pub(super) fn listed_schema(&self) -> Option<&'a str> {
        let named = |schema: &&str| !schema.is_empty();
        self.schema.filter(named).or_else(|| {
            let mut schemas = self
                .tables
                .iter()
                .map(|table| &table.table)
                .chain(self.unreadable)
                .filter_map(|table| table.schema.as_deref())
                .filter(named);
            let first = schemas.next()?;
            schemas.all(|schema| schema == first).then_some(first)
        })
    }
}
