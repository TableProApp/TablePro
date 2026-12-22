/// How a table keeps its rows, where that limits the types a column of
/// it can take. An engine that has no such limit says nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TableStorage {
    /// A SQLite STRICT table, whose columns take only its own types.
    pub strict: bool,
    /// A SAP HANA row table, which holds no spatial type.
    pub row_store: bool,
}
