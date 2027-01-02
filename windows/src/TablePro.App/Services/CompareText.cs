using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

internal static class CompareText
{
    public static string Status(CompareRow row) => row.Diff.Status switch
    {
        TableDiffStatus.OnlyInSource => Strings.Get("CompareStatusOnlyInSource"),
        TableDiffStatus.OnlyInTarget => Strings.Get("CompareStatusOnlyInTarget"),
        TableDiffStatus.Identical => Strings.Get("CompareStatusIdentical"),
        TableDiffStatus.Unreadable unreadable => Strings.Get("CompareStatusUnreadable" + unreadable.Side),
        TableDiffStatus.OtherKind { InSource: true } => Strings.Get("CompareStatusOtherKindSource"),
        TableDiffStatus.OtherKind => Strings.Get("CompareStatusOtherKindTarget"),
        _ when row.Steps.Count == 0 => Strings.Get("CompareStatusDiffersLeft"),
        _ => Strings.Get("CompareStatusDiffers"),
    };

    public static string Change(TableChange change) => change switch
    {
        TableChange.TableRenamed renamed => Strings.Format("CompareChangeTableRenamed", renamed.To),
        TableChange.ColumnAdded added => Strings.Format("CompareChangeColumnAdded", added.Column, added.Type),
        TableChange.ColumnDropped dropped => Strings.Format("CompareChangeColumnDropped", dropped.Column),
        TableChange.ColumnRenamed renamed => Strings.Format("CompareChangeColumnRenamed", renamed.From, renamed.To),
        TableChange.ColumnTypeChanged type => Strings.Format("CompareChangeColumnType", type.Column, type.From, type.To),
        TableChange.ColumnChanged changed => Strings.Format("CompareChangeColumn" + changed.Attribute, changed.Column),
        TableChange.PrimaryKeyChanged { Columns.Count: 0 } => Strings.Get("CompareChangePrimaryKeyDropped"),
        TableChange.PrimaryKeyChanged key => Strings.Format("CompareChangePrimaryKey", Strings.ListAnd(key.Columns)),
        TableChange.IndexAdded added => Strings.Format("CompareChangeIndexAdded", added.Index),
        TableChange.IndexDropped dropped => Strings.Format("CompareChangeIndexDropped", dropped.Index),
        TableChange.ForeignKeyAdded added => Strings.Format("CompareChangeForeignKeyAdded", added.Key),
        TableChange.ForeignKeyDropped dropped => Strings.Format("CompareChangeForeignKeyDropped", dropped.Key),
        TableChange.CharacterSetChanged set => Strings.Format("CompareChangeCharacterSet", set.CharacterSet, set.Collation),
        TableChange.NextAutoIncrementChanged next => Strings.Format("CompareChangeNextNumber", next.Value),
        _ => string.Empty,
    };

    // What still differs once the script has run.
    public static string Note(SchemaDiffNote note) => note switch
    {
        SchemaDiffNote.IndexNameDiffers index => Strings.Format("CompareNoteIndexName", index.Source, index.Target),
        SchemaDiffNote.ForeignKeyNameDiffers key => Strings.Format("CompareNoteForeignKeyName", key.Source, key.Target),
        SchemaDiffNote.ForeignKeyValidationDiffers key => Strings.Format("CompareNoteForeignKeyValidation", key.Name),
        SchemaDiffNote.PrimaryKeyOptionsDiffer => Strings.Get("CompareNotePrimaryKeyOptions"),
        SchemaDiffNote.IndexUnreadable index => Strings.Format("CompareNoteIndexUnreadable", index.Name),
        SchemaDiffNote.ColumnDiffers column =>
            Strings.Format("CompareNoteColumn", column.Column, Strings.Get("CompareFacet" + column.Facet)),
        SchemaDiffNote.ColumnOrderDiffers => Strings.Get("CompareNoteColumnOrder"),
        SchemaDiffNote.PartitioningDiffers => Strings.Get("CompareNotePartitioning"),
        SchemaDiffNote.EngineDiffers engine => Strings.Format("CompareNoteEngine", engine.Source, engine.Target),
        _ => string.Empty,
    };

    public static string Refusal(SchemaSyncRefusal refusal) => refusal switch
    {
        SchemaSyncRefusal.Build build => DesignText.Blocker(build.Blocker),
        SchemaSyncRefusal.ReferencedBy referenced =>
            Strings.Format("CompareRefusedReferenced", Strings.ListAnd(referenced.Keys)),
        SchemaSyncRefusal.DependsOn depends => Strings.Format("CompareRefusedDependsOn", depends.Table.Name),
        SchemaSyncRefusal.Partitioned => Strings.Get("CompareRefusedPartitioned"),
        SchemaSyncRefusal.ForeignKeyClause key => Strings.Format("CompareRefusedForeignKeyClause", key.Key, key.Clause),
        SchemaSyncRefusal.MayBeHidden => Strings.Get("CompareRefusedMayBeHidden"),
        SchemaSyncRefusal.MayExist => Strings.Get("CompareRefusedMayExist"),
        _ => string.Empty,
    };

    public static string Summary(CompareSummary summary, SchemaComparison comparison) => Strings.Sentences(
        summary.Dropped > 0 ? Strings.Plural("CompareDrops", summary.Dropped, summary.Dropped) : null,
        summary.LosesData ? Strings.Get("CompareLosesData") : null,
        comparison.RequiresConfirmation
            ? Strings.Get(comparison.ScriptUndoesItself ? "CompareUndoesItself" : "CompareStopsHalfway")
            : null,
        summary.Refused > 0 ? Strings.Plural("CompareRefused", summary.Refused, summary.Refused) : null,
        summary.Unreadable > 0 ? Strings.Plural("CompareUnreadable", summary.Unreadable, summary.Unreadable) : null);

    public static string Server(ServerIdentity? server) => server switch
    {
        null => string.Empty,
        { Version: { Length: > 0 } version } => $"{server.Product} {version}",
        _ => server.Product,
    };
}
