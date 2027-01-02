namespace TablePro.Interop;

public sealed record SchemaDiffOptions(
    bool IgnoreIdentifierCase = true,
    bool IgnoreColumnOrder = true,
    bool IgnoreComments = true,
    bool IgnoreCollation = true,
    bool IgnoreAutoIncrementSeed = true)
{
    public static SchemaDiffOptions Default { get; } = new();
}

public enum UnreadableSide
{
    Source,
    Target,
    Both,
}

public abstract record TableDiffStatus
{
    private TableDiffStatus()
    {
    }

    public sealed record OnlyInSource : TableDiffStatus
    {
        public static OnlyInSource Instance { get; } = new();
    }

    public sealed record OnlyInTarget : TableDiffStatus
    {
        public static OnlyInTarget Instance { get; } = new();
    }

    public sealed record Differs : TableDiffStatus
    {
        public static Differs Instance { get; } = new();
    }

    public sealed record Identical : TableDiffStatus
    {
        public static Identical Instance { get; } = new();
    }

    public sealed record Unreadable(UnreadableSide Side) : TableDiffStatus;

    // One side has the name as a view or a foreign table.
    public sealed record OtherKind(bool InSource) : TableDiffStatus;
}

public enum ColumnFacet
{
    Generated,
    Numbering,
    OnUpdate,
    TypeValues,
    Collation,
    Visibility,
    SpatialReference,
    Sparse,
    Masking,
    Check,
    Storage,
    Compression,
}

public abstract record SchemaDiffNote
{
    private SchemaDiffNote()
    {
    }

    public sealed record IndexNameDiffers(string Source, string Target) : SchemaDiffNote;

    public sealed record ForeignKeyNameDiffers(string Source, string Target) : SchemaDiffNote;

    public sealed record ForeignKeyValidationDiffers(string Name) : SchemaDiffNote;

    public sealed record PrimaryKeyOptionsDiffer : SchemaDiffNote
    {
        public static PrimaryKeyOptionsDiffer Instance { get; } = new();
    }

    public sealed record IndexUnreadable(string Name) : SchemaDiffNote;

    public sealed record ColumnDiffers(string Column, ColumnFacet Facet) : SchemaDiffNote;

    public sealed record ColumnOrderDiffers : SchemaDiffNote
    {
        public static ColumnOrderDiffers Instance { get; } = new();
    }

    public sealed record PartitioningDiffers : SchemaDiffNote
    {
        public static PartitioningDiffers Instance { get; } = new();
    }

    public sealed record EngineDiffers(string Source, string Target) : SchemaDiffNote;
}

public enum ColumnTrait
{
    Nullability,
    Default,
    AutoIncrement,
    Comment,
    Collation,
}

// One thing the script does to a table both sides have.
public abstract record TableChange
{
    private TableChange()
    {
    }

    public sealed record TableRenamed(string To) : TableChange;

    public sealed record ColumnAdded(string Column, string Type) : TableChange;

    public sealed record ColumnDropped(string Column) : TableChange;

    public sealed record ColumnRenamed(string From, string To) : TableChange;

    public sealed record ColumnTypeChanged(string Column, string From, string To) : TableChange;

    public sealed record ColumnChanged(string Column, ColumnTrait Attribute) : TableChange;

    // No columns: the table is left without a key.
    public sealed record PrimaryKeyChanged(IReadOnlyList<string> Columns) : TableChange;

    public sealed record IndexAdded(string Index) : TableChange;

    public sealed record IndexDropped(string Index) : TableChange;

    public sealed record ForeignKeyAdded(string Key) : TableChange;

    public sealed record ForeignKeyDropped(string Key) : TableChange;

    public sealed record CharacterSetChanged(string CharacterSet, string Collation) : TableChange;

    public sealed record NextAutoIncrementChanged(ulong Value) : TableChange;
}

// Changes is empty for a table only one side has; Notes say what the script leaves different.
public sealed record TableDiffEntry(
    TableName? Source,
    TableName? Target,
    TableDiffStatus Status,
    bool HasChanges,
    IReadOnlyList<TableChange> Changes,
    IReadOnlyList<SchemaDiffNote> Notes);

public enum SyncAction
{
    DropForeignKeys,
    Drop,
    Alter,
    Create,
    AddForeignKeys,
}

// A step's Script is there to be read. Only the comparison's Script runs them safely (docs/interop.md).
public sealed record SyncStep(
    TableName Table,
    SyncAction Action,
    string Script,
    IReadOnlyList<DestructiveChange> Destructive,
    long Operations);

public abstract record SchemaSyncRefusal
{
    private SchemaSyncRefusal()
    {
    }

    public sealed record Build(SaveBlocker Blocker) : SchemaSyncRefusal;

    public sealed record ReferencedBy(IReadOnlyList<string> Keys) : SchemaSyncRefusal;

    public sealed record DependsOn(TableName Table) : SchemaSyncRefusal;

    public sealed record Partitioned : SchemaSyncRefusal
    {
        public static Partitioned Instance { get; } = new();
    }

    public sealed record ForeignKeyClause(string Key, string Clause) : SchemaSyncRefusal;

    // The source's login may not see every table, so one that looks gone is not dropped.
    public sealed record MayBeHidden : SchemaSyncRefusal
    {
        public static MayBeHidden Instance { get; } = new();
    }

    // The same for the target's login, so one that looks missing is not created.
    public sealed record MayExist : SchemaSyncRefusal
    {
        public static MayExist Instance { get; } = new();
    }
}

public sealed record RefusedTable(TableName Table, SchemaSyncRefusal Refusal);

public sealed record SchemaComparison(
    IReadOnlyList<TableDiffEntry> Tables,
    IReadOnlyList<SyncStep> Steps,
    IReadOnlyList<RefusedTable> Refused,
    string Script,
    bool ScriptUndoesItself,
    bool HasChanges,
    bool RequiresConfirmation);
