/// A difference no statement of a sync removes. The app writes the
/// sentence.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SchemaDiffNote {
    /// The indexes do the same under two names, and stay as they are.
    IndexNameDiffers {
        source: String,
        target: String,
    },
    ForeignKeyNameDiffers {
        source: String,
        target: String,
    },
    /// One side never checked the key against the rows it already had.
    ForeignKeyValidationDiffers(String),
    /// The primary keys have the same columns and other options, such as
    /// DEFERRABLE or INCLUDE. A sync writes the columns alone.
    PrimaryKeyOptionsDiffer,
    /// The source's statement for the index could not be read, so the
    /// index is left out rather than made again as another one.
    IndexUnreadable(String),
    ColumnDiffers {
        column: String,
        facet: ColumnFacet,
    },
    /// Columns both sides have stand in another order.
    ColumnOrderDiffers,
    /// The rows are split into other partitions, or on one side only.
    PartitioningDiffers,
    /// The storage engines of a MySQL table.
    EngineDiffers {
        source: String,
        target: String,
    },
}

/// A part of a column that a sync compares and does not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnFacet {
    /// The expression the server computes the column from, or whether it
    /// computes it at all.
    Generated,
    /// How the column numbers itself, or by which steps.
    Numbering,
    /// MySQL's ON UPDATE.
    OnUpdate,
    /// The values of an enum type both sides name alike.
    TypeValues,
    Collation,
    Visibility,
    SpatialReference,
    Sparse,
    Masking,
    /// A CHECK the column itself carries, as MariaDB keeps one.
    Check,
    Storage,
    Compression,
}
