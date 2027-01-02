use super::SchemaObjectKind;

/// A plan that copies the table's rows into a new table and drops the
/// old one, where the engine's ALTER TABLE cannot make the change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableRebuild {
    /// The indexes, triggers and views the plan drops, with the table or
    /// on their own, and makes again from the SQL the schema stored.
    pub recreated: Vec<RecreatedObject>,
    /// The copied rows get new rowids, so anything outside the schema
    /// that kept one no longer finds its row.
    pub renumbers_rowids: bool,
    /// A column that becomes the rowid, by its final name. SQLite gives a
    /// NULL copied into it a new number, so the plan stops instead when
    /// the column holds one.
    pub numbered_column: Option<String>,
    pub script: RebuildScript,
}

/// What the plan's text needs to be safe where the app does not run it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RebuildScript {
    /// Where the plan makes the new table, copies the rows and drops the
    /// old table.
    pub create: usize,
    pub copy: usize,
    pub drop: usize,
    /// Reads how many things already have the new table's name, and 0.
    pub name_taken: String,
    /// Reads how many rows the new table has and how many the old one.
    pub rows: String,
    /// The foreign keys to look at, in the table and in the ones that
    /// point at it.
    pub key_checks: Vec<RebuildKeyCheck>,
    /// Reads how many of the names the plan leaves behind are there, and
    /// how many there should be.
    pub names: String,
    /// Whether the engine keeps a transaction open from one statement to
    /// the next.
    pub keeps_transaction: bool,
    /// Whether another table's key, or a view or a trigger elsewhere,
    /// needs the table.
    pub needed_elsewhere: bool,
}

/// The rows of one table that break a foreign key, as the app's own save
/// compares them: a key the edit keeps may have as many as it had, and
/// one it adds may have none. Each reads a number.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RebuildKeyCheck {
    pub kept_before: String,
    pub kept_after: String,
    /// `None` where the edit adds no key.
    pub added_after: Option<String>,
    /// Reads the rows of the table that break a key once the edit is made,
    /// for the person who runs the script.
    pub listed: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecreatedObject {
    pub kind: SchemaObjectKind,
    pub name: String,
}
