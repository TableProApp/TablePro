use std::fmt;

/// A part of a table the catalogue shows is there and the login may not
/// read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum UnseenPart {
    ColumnDefault(String),
    ComputedColumn(String),
    IndexFilter(String),
    /// A key whose other table the login can't see.
    ForeignKey(String),
}

impl fmt::Display for UnseenPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ColumnDefault(name) => write!(f, "the default of column {name}"),
            Self::ComputedColumn(name) => write!(f, "what column {name} computes"),
            Self::IndexFilter(name) => write!(f, "index {name}, for its filter"),
            Self::ForeignKey(name) => write!(f, "foreign key {name}, for the table it points at"),
        }
    }
}
