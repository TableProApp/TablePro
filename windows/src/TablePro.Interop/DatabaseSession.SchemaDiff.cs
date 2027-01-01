using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed partial class DatabaseSession
{
    // Read-only comparison of this session's schema against target's schema, plus the DDL sync preview script.
    public async Task<SchemaComparison> CompareSchemasAsync(
        DatabaseSession target,
        string? sourceSchema = null,
        string? targetSchema = null,
        SchemaDiffOptions? options = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(target);
        var chosen = options ?? SchemaDiffOptions.Default;
        var arg = new Native.SchemaDiffOptionsArg(
            chosen.IgnoreIdentifierCase,
            chosen.IgnoreColumnOrder,
            chosen.IgnoreComments,
            chosen.IgnoreCollation,
            chosen.IgnoreAutoIncrementSeed);
        var result = await CoreCall.RunAsync(
                token => Handle.CompareSchemas(target.Handle, sourceSchema, targetSchema, arg, token),
                cancellationToken)
            .ConfigureAwait(false);
        return new SchemaComparison(
            [.. result.Tables.Select(MapTableDiff)],
            [.. result.Steps.Select(MapSyncStep)],
            [.. result.Refused.Select(MapRefusedTable)],
            result.Script,
            result.HasChanges,
            result.RequiresConfirmation);
    }

    private static TableDiffEntry MapTableDiff(Native.TableDiffSummary diff) => new(
        diff.Source is { } source ? new TableName(source.Schema, source.Name) : null,
        diff.Target is { } target ? new TableName(target.Schema, target.Name) : null,
        diff.Status switch
        {
            Native.TableDiffStatusTag.OnlyInSource => TableDiffStatus.OnlyInSource.Instance,
            Native.TableDiffStatusTag.OnlyInTarget => TableDiffStatus.OnlyInTarget.Instance,
            Native.TableDiffStatusTag.Differs => TableDiffStatus.Differs.Instance,
            Native.TableDiffStatusTag.Identical => TableDiffStatus.Identical.Instance,
            Native.TableDiffStatusTag.Unreadable unreadable => new TableDiffStatus.Unreadable(unreadable.Side switch
            {
                Native.UnreadableSideTag.Source => UnreadableSide.Source,
                Native.UnreadableSideTag.Target => UnreadableSide.Target,
                Native.UnreadableSideTag.Both => UnreadableSide.Both,
                _ => throw new ArgumentOutOfRangeException(nameof(diff), unreadable.Side, "Unknown unreadable side."),
            }),
            _ => throw new ArgumentOutOfRangeException(nameof(diff), diff.Status, "Unknown table diff status."),
        },
        diff.HasChanges,
        checked((long)diff.ChangeCount),
        [.. diff.Notes.Select(MapDiffNote)]);

    private static SchemaDiffNote MapDiffNote(Native.SchemaDiffNoteTag note) => note switch
    {
        Native.SchemaDiffNoteTag.IndexNameDiffers index => new SchemaDiffNote.IndexNameDiffers(index.Source, index.Target),
        Native.SchemaDiffNoteTag.ForeignKeyNameDiffers fk => new SchemaDiffNote.ForeignKeyNameDiffers(fk.Source, fk.Target),
        Native.SchemaDiffNoteTag.ForeignKeyValidationDiffers fk => new SchemaDiffNote.ForeignKeyValidationDiffers(fk.Name),
        Native.SchemaDiffNoteTag.PrimaryKeyOptionsDiffer => SchemaDiffNote.PrimaryKeyOptionsDiffer.Instance,
        Native.SchemaDiffNoteTag.IndexUnreadable index => new SchemaDiffNote.IndexUnreadable(index.Name),
        Native.SchemaDiffNoteTag.ColumnDiffers col => new SchemaDiffNote.ColumnDiffers(col.Column, MapFacet(col.Facet)),
        Native.SchemaDiffNoteTag.ColumnOrderDiffers => SchemaDiffNote.ColumnOrderDiffers.Instance,
        Native.SchemaDiffNoteTag.PartitioningDiffers => SchemaDiffNote.PartitioningDiffers.Instance,
        Native.SchemaDiffNoteTag.EngineDiffers engine => new SchemaDiffNote.EngineDiffers(engine.Source, engine.Target),
        _ => throw new ArgumentOutOfRangeException(nameof(note)),
    };

    private static ColumnFacet MapFacet(Native.ColumnFacetTag facet) => facet switch
    {
        Native.ColumnFacetTag.Generated => ColumnFacet.Generated,
        Native.ColumnFacetTag.Numbering => ColumnFacet.Numbering,
        Native.ColumnFacetTag.OnUpdate => ColumnFacet.OnUpdate,
        Native.ColumnFacetTag.TypeValues => ColumnFacet.TypeValues,
        Native.ColumnFacetTag.Collation => ColumnFacet.Collation,
        Native.ColumnFacetTag.Visibility => ColumnFacet.Visibility,
        Native.ColumnFacetTag.SpatialReference => ColumnFacet.SpatialReference,
        Native.ColumnFacetTag.Sparse => ColumnFacet.Sparse,
        Native.ColumnFacetTag.Masking => ColumnFacet.Masking,
        Native.ColumnFacetTag.Check => ColumnFacet.Check,
        Native.ColumnFacetTag.Storage => ColumnFacet.Storage,
        Native.ColumnFacetTag.Compression => ColumnFacet.Compression,
        _ => throw new ArgumentOutOfRangeException(nameof(facet), facet, "Unknown column facet."),
    };

    private static SyncStep MapSyncStep(Native.SyncStepInfo step) => new(
        new TableName(step.Table.Schema, step.Table.Name),
        step.Action switch
        {
            Native.SyncActionTag.DropForeignKeys => SyncAction.DropForeignKeys,
            Native.SyncActionTag.Drop => SyncAction.Drop,
            Native.SyncActionTag.Alter => SyncAction.Alter,
            Native.SyncActionTag.Create => SyncAction.Create,
            Native.SyncActionTag.AddForeignKeys => SyncAction.AddForeignKeys,
            _ => throw new ArgumentOutOfRangeException(nameof(step), step.Action, "Unknown sync action."),
        },
        step.Statements,
        [.. step.Destructive.Select(Designer.Destructive)],
        checked((long)step.Operations));

    private static RefusedTable MapRefusedTable(Native.RefusedTableInfo refused) => new(
        new TableName(refused.Table.Schema, refused.Table.Name),
        refused.Refusal switch
        {
            Native.SyncRefusalTag.Build build => new SchemaSyncRefusal.Build(Designer.Blocker(build.Blocker)),
            Native.SyncRefusalTag.ReferencedBy referenced => new SchemaSyncRefusal.ReferencedBy(referenced.Keys),
            Native.SyncRefusalTag.DependsOn depends => new SchemaSyncRefusal.DependsOn(new TableName(depends.Table.Schema, depends.Table.Name)),
            Native.SyncRefusalTag.Partitioned => SchemaSyncRefusal.Partitioned.Instance,
            Native.SyncRefusalTag.ForeignKeyClause fk => new SchemaSyncRefusal.ForeignKeyClause(fk.Key, fk.Clause),
            _ => throw new ArgumentOutOfRangeException(nameof(refused)),
        });
}
