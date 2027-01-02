using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed partial class DatabaseSession
{
    // Whether the engine's tables can be compared, false once the session has closed.
    public bool ComparesSchemas => Handle.ComparesSchemas();

    // What makes target's tables like this session's. It only reads, on both sides.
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
            result.ScriptUndoesItself,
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
            Native.TableDiffStatusTag.OtherKind other => new TableDiffStatus.OtherKind(other.InSource),
            _ => throw new ArgumentOutOfRangeException(nameof(diff), diff.Status, "Unknown table diff status."),
        },
        diff.HasChanges,
        [.. diff.Changes.Select(MapChange)],
        [.. diff.Notes.Select(MapDiffNote)]);

    private static TableChange MapChange(Native.TableChangeTag change) => change switch
    {
        Native.TableChangeTag.TableRenamed renamed => new TableChange.TableRenamed(renamed.To),
        Native.TableChangeTag.ColumnAdded added => new TableChange.ColumnAdded(added.Column, added.TypeText),
        Native.TableChangeTag.ColumnDropped dropped => new TableChange.ColumnDropped(dropped.Column),
        Native.TableChangeTag.ColumnRenamed renamed => new TableChange.ColumnRenamed(renamed.From, renamed.To),
        Native.TableChangeTag.ColumnTypeChanged type => new TableChange.ColumnTypeChanged(type.Column, type.From, type.To),
        Native.TableChangeTag.ColumnChanged changed => new TableChange.ColumnChanged(changed.Column, MapTrait(changed.Attribute)),
        Native.TableChangeTag.PrimaryKeyChanged key => new TableChange.PrimaryKeyChanged(key.Columns),
        Native.TableChangeTag.IndexAdded added => new TableChange.IndexAdded(added.Index),
        Native.TableChangeTag.IndexDropped dropped => new TableChange.IndexDropped(dropped.Index),
        Native.TableChangeTag.ForeignKeyAdded added => new TableChange.ForeignKeyAdded(added.Key),
        Native.TableChangeTag.ForeignKeyDropped dropped => new TableChange.ForeignKeyDropped(dropped.Key),
        Native.TableChangeTag.CharacterSetChanged set => new TableChange.CharacterSetChanged(set.CharacterSet, set.Collation),
        Native.TableChangeTag.NextAutoIncrementChanged next => new TableChange.NextAutoIncrementChanged(next.Value),
        _ => throw new ArgumentOutOfRangeException(nameof(change)),
    };

    private static ColumnTrait MapTrait(Native.ColumnAttributeTag attribute) => attribute switch
    {
        Native.ColumnAttributeTag.Nullability => ColumnTrait.Nullability,
        Native.ColumnAttributeTag.Default => ColumnTrait.Default,
        Native.ColumnAttributeTag.AutoIncrement => ColumnTrait.AutoIncrement,
        Native.ColumnAttributeTag.Comment => ColumnTrait.Comment,
        Native.ColumnAttributeTag.Collation => ColumnTrait.Collation,
        _ => throw new ArgumentOutOfRangeException(nameof(attribute), attribute, "Unknown column attribute."),
    };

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
        step.Script,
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
            Native.SyncRefusalTag.MayBeHidden => SchemaSyncRefusal.MayBeHidden.Instance,
            Native.SyncRefusalTag.MayExist => SchemaSyncRefusal.MayExist.Instance,
            _ => throw new ArgumentOutOfRangeException(nameof(refused)),
        });
}
