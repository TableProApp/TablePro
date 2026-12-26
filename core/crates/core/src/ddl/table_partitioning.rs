use crate::meta::TableRef;

/// How the rows of a table are split into partitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TablePartitioning {
    /// Into parts of the table itself, which every change to it reaches,
    /// as on MySQL and SQL Server. `scheme` is the server's own text.
    Parts { scheme: String },
    /// Into tables of their own, as on PostgreSQL. A change to this one
    /// changes them, and dropping it drops them.
    Parent { scheme: String },
    /// One of those tables. Its columns, and the keys and indexes of its
    /// parent, are the parent's to change.
    Partition {
        parent: TableRef,
        bound: String,
        /// Set where the partition is split again.
        scheme: Option<String>,
    },
}

impl TablePartitioning {
    /// Whether the table and its partitions are tables apart, so a change
    /// to one of them is a change to another.
    pub fn spans_tables(&self) -> bool {
        !matches!(self, Self::Parts { .. })
    }
}
