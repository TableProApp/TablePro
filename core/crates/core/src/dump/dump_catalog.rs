use crate::meta::TableRef;

/// What a dump covers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DumpScope {
    /// Every schema of the connection's database, the engine's own left
    /// out. On an engine whose databases are its schemas, the database the
    /// connection is in.
    Database,
    Schema(String),
}

/// Where an object goes in the file, in the order a restore needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DumpSection {
    /// Schemas, extensions, types, sequences, routines a table can name,
    /// and the tables themselves.
    BeforeData,
    /// What would slow the rows down or refuse them in the wrong order:
    /// sequence positions, keys, indexes, foreign keys, comments.
    AfterData,
    /// Views and routines, ordered by the names their text mentions.
    Programs,
    /// Last, so loading the rows fires none of them.
    Triggers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DumpObjectKind {
    Schema,
    Extension,
    Collation,
    Type,
    Sequence,
    Function,
    Procedure,
    /// An Oracle package or its body.
    Package,
    Table,
    Index,
    Constraint,
    ForeignKey,
    SequenceValue,
    Comment,
    View,
    MaterializedView,
    Trigger,
    Dictionary,
}

impl DumpObjectKind {
    /// The word the file's comment line names the object with.
    pub fn label(self) -> &'static str {
        match self {
            Self::Schema => "Schema",
            Self::Extension => "Extension",
            Self::Collation => "Collation",
            Self::Type => "Type",
            Self::Sequence => "Sequence",
            Self::Function => "Function",
            Self::Procedure => "Procedure",
            Self::Package => "Package",
            Self::Table => "Table",
            Self::Index => "Index",
            Self::Constraint => "Constraint",
            Self::ForeignKey => "Foreign key",
            Self::SequenceValue => "Sequence value",
            Self::Comment => "Comment",
            Self::View => "View",
            Self::MaterializedView => "Materialized view",
            Self::Trigger => "Trigger",
            Self::Dictionary => "Dictionary",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpStatement {
    /// The statement with no terminator.
    pub sql: String,
    /// It holds a routine body with semicolons of its own, which MySQL's
    /// client reads as one statement only inside a `DELIMITER` block.
    pub body: bool,
}

impl DumpStatement {
    pub fn new(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            body: false,
        }
    }

    pub fn body(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            body: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpObject {
    pub kind: DumpObjectKind,
    pub section: DumpSection,
    pub schema: Option<String>,
    pub name: String,
    pub statements: Vec<DumpStatement>,
    /// The table a CREATE TABLE makes, so it follows the order the rows
    /// load in.
    pub table: Option<TableRef>,
    /// What to write instead in a dump without rows, such as a
    /// materialized view made `WITH NO DATA`.
    pub without_rows: Option<Vec<DumpStatement>>,
}

impl DumpObject {
    pub fn new(
        kind: DumpObjectKind,
        section: DumpSection,
        schema: Option<String>,
        name: impl Into<String>,
        statements: Vec<DumpStatement>,
    ) -> Self {
        Self {
            kind,
            section,
            schema,
            name: name.into(),
            statements,
            table: None,
            without_rows: None,
        }
    }

    /// A CREATE TABLE, placed in the table order.
    pub fn table(table: TableRef, statements: Vec<DumpStatement>) -> Self {
        Self {
            kind: DumpObjectKind::Table,
            section: DumpSection::BeforeData,
            schema: table.schema.clone(),
            name: table.name.clone(),
            statements,
            table: Some(table),
            without_rows: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpTable {
    /// As the connection reads it.
    pub table: TableRef,
    /// The tables it must come after: those its foreign keys point at
    /// where the engine checks them as rows load, and a partition's
    /// parent.
    pub references: Vec<TableRef>,
    /// Whether its rows are read. A partitioned table's rows are its
    /// partitions'.
    pub rows: bool,
    /// A row can point at a row of its own table and the engine checks
    /// that as each statement ends, so each row goes in a statement of
    /// its own.
    pub one_row_per_insert: bool,
    /// Columns the server fills on its own that the file's CREATE makes
    /// ordinary, so their values are written: SQL Server's period
    /// columns, and a computed one whose formula the login may not read.
    pub plain_columns: Vec<String>,
}

impl DumpTable {
    pub fn new(table: TableRef) -> Self {
        Self {
            table,
            references: Vec::new(),
            rows: true,
            one_row_per_insert: false,
            plain_columns: Vec::new(),
        }
    }
}

// One table on its own, for a file that writes its rows in between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableScript {
    pub create: Vec<DumpStatement>,
    // Its keys, indexes and comments, each in the state it is in.
    pub after_rows: Vec<DumpStatement>,
    // For when every table they point at is there.
    pub foreign_keys: Vec<DumpStatement>,
}

/// An object the dump leaves out, or a part of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpSkip {
    pub kind: DumpObjectKind,
    pub schema: Option<String>,
    pub name: String,
    pub reason: DumpSkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DumpSkipReason {
    /// The server gave no text for it, as for an object the login may
    /// not read.
    NoDefinition,
    /// Its code is encrypted on the server.
    Encrypted,
    /// Its code is a .NET assembly, not SQL.
    ClrRoutine,
    /// Its text holds a line a client reads as the end of a batch, such
    /// as a SQL Server line that is only `GO`, so no file can carry it
    /// whole.
    SplitsApart,
    /// Its text hides a secret the server will not show, such as a
    /// password.
    HiddenSecret,
    /// The dump writes no object of its kind, such as a foreign table or
    /// an aggregate.
    NotSupported,
    /// Its definition is in the file but not the rows it stores, such as
    /// a materialized view that refills only from rows inserted later.
    RowsNotCarried,
    /// Its rows live on another server, which a load would write to.
    RemoteRows,
    /// Row-level security shows the login only some of its rows, so none
    /// go in the file.
    RowsFiltered,
    /// The login may not read it, such as a sequence's position.
    NotReadable,
    /// A partition whose generated column's expression differs from its
    /// parent's, which `PARTITION OF` makes it take: the file's rows get
    /// the parent's values.
    ExpressionNotCarried,
    /// A SQL Server table with a system-time period, written as an
    /// ordinary table with its period columns' values. Its history table
    /// is an ordinary table too.
    VersioningNotCarried,
    /// A partitioned table, written as an ordinary one with all its rows.
    PartitioningNotCarried,
    /// A column, `table.column`, in the file without the default the login
    /// may not read.
    DefaultNotCarried,
    /// A computed column, `table.column`, whose formula the login may not
    /// read, written as an ordinary one with its values.
    FormulaNotCarried,
}

/// What a dump of one scope writes, read from the catalog in one go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DumpCatalog {
    pub objects: Vec<DumpObject>,
    pub tables: Vec<DumpTable>,
    pub skipped: Vec<DumpSkip>,
}
