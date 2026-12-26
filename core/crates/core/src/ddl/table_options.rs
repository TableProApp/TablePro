/// A table's own default character set and collation, its next
/// AUTO_INCREMENT value and its storage engine, on a database whose
/// tables carry them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableOptions {
    pub character_set: Option<String>,
    pub collation: Option<String>,
    /// The number the next inserted row takes, `None` when no column of
    /// the table numbers itself.
    pub next_auto_increment: Option<u64>,
    /// The storage engine, such as InnoDB. The structure tab does not
    /// change it.
    pub engine: Option<String>,
}
