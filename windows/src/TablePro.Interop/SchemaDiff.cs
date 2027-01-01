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

public sealed record TableDiffEntry(
    TableName? Source,
    TableName? Target,
    TableDiffStatus Status,
    bool HasChanges,
    long ChangeCount,
    IReadOnlyList<SchemaDiffNote> Notes);

public enum SyncAction
{
    DropForeignKeys,
    Drop,
    Alter,
    Create,
    AddForeignKeys,
}

public sealed record SyncStep(
    TableName Table,
    SyncAction Action,
    IReadOnlyList<string> Statements,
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
}

public sealed record RefusedTable(TableName Table, SchemaSyncRefusal Refusal);

public sealed record SchemaComparison(
    IReadOnlyList<TableDiffEntry> Tables,
    IReadOnlyList<SyncStep> Steps,
    IReadOnlyList<RefusedTable> Refused,
    string Script,
    bool HasChanges,
    bool RequiresConfirmation);
