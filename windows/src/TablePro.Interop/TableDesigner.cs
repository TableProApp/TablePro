using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A column as the designer edits it. TypeText and DefaultText are what the user typed; the core resolves them with the
// connection's dialect. OriginalName names the column this one started from, null for a new one.
public sealed record DraftColumn(
    string? OriginalName,
    string Name,
    string TypeText,
    bool Nullable,
    bool PrimaryKey,
    bool AutoIncrement,
    string DefaultText,
    string? Comment,
    string? CharacterSet,
    string? Collation);

public enum ReferentialAction
{
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

public abstract record DraftIndexKey
{
    private DraftIndexKey()
    {
    }

    public sealed record Column(string Name, bool Descending) : DraftIndexKey;

    public sealed record Expression(string Sql, bool Descending) : DraftIndexKey;
}

public sealed record DraftIndex(
    string Name,
    IReadOnlyList<DraftIndexKey> Keys,
    bool Unique,
    bool Primary,
    string? Predicate);

public sealed record DraftForeignKey(
    string Name,
    IReadOnlyList<string> Columns,
    string? RefSchema,
    string RefTable,
    IReadOnlyList<string> RefColumns,
    ReferentialAction? OnDelete,
    ReferentialAction? OnUpdate);

// ConvertsColumns rewrites every text column to the table's character set. NextAutoIncrement is the next numbered value;
// NextAutoIncrementText is the field as typed, which the core reads against the numbered column and which wins when set.
public sealed record DraftTableOptions(
    string? CharacterSet,
    string? Collation,
    bool ConvertsColumns,
    long? NextAutoIncrement,
    string? NextAutoIncrementText = null);

// The whole draft the designer plans. For an existing table the app starts from StartingDraft and edits it.
public sealed record TableDraft(
    string? Schema,
    string Name,
    IReadOnlyList<DraftColumn> Columns,
    IReadOnlyList<DraftIndex> Indexes,
    IReadOnlyList<DraftForeignKey> ForeignKeys,
    DraftTableOptions? Options);

// A part of the save that loses data or drops something it has to make again, named before it runs.
public abstract record DestructiveChange
{
    private DestructiveChange()
    {
    }

    // Only a schema compare's script drops a table.
    public sealed record DropTable(string Table) : DestructiveChange;

    // Recreated names the objects made again; RenumbersRowids says the rebuilt table renumbers unkeyed rows.
    public sealed record RebuildTable(IReadOnlyList<string> Recreated, bool RenumbersRowids) : DestructiveChange;

    public sealed record DropColumn(string Column) : DestructiveChange;

    public sealed record ChangeColumnType(string Column, string From, string To) : DestructiveChange;

    public sealed record SetNotNull(string Column) : DestructiveChange;

    public sealed record ConvertCharacterSet : DestructiveChange;

    public sealed record ChangeColumnCharacterSet(string Column) : DestructiveChange;

    public sealed record DropIndex(string Index) : DestructiveChange;

    public sealed record DropForeignKey(string Key) : DestructiveChange;
}

// Why the engine refuses one change, which the app words beside the control it turns off.
public abstract record ChangeRefusal
{
    private ChangeRefusal()
    {
    }

    public sealed record EngineUnsupported : ChangeRefusal
    {
        public static EngineUnsupported Instance { get; } = new();
    }

    // A sorting or partition key column, which only a table rebuild can change.
    public sealed record KeyColumn : ChangeRefusal;

    public sealed record GeneratedColumn : ChangeRefusal;

    public sealed record IdentityColumn : ChangeRefusal;

    public sealed record NotAnInteger : ChangeRefusal;

    // The engine numbers the column while it is the table's integer key.
    public sealed record AlwaysNumbered : ChangeRefusal;

    public sealed record AttributeNotModeled(string Attribute) : ChangeRefusal;

    public sealed record ColumnInUse(IReadOnlyList<string> Users) : ChangeRefusal;

    public sealed record ReferencedByForeignKeys(IReadOnlyList<string> Keys) : ChangeRefusal;

    public sealed record UnreadableDefinition : ChangeRefusal;

    public sealed record UnseenDefault : ChangeRefusal;

    public sealed record AttributeConflicts(string Attribute) : ChangeRefusal;

    public sealed record NamesRenamedColumn(string Column) : ChangeRefusal;

    public sealed record InsertedByPosition(IReadOnlyList<string> Triggers) : ChangeRefusal;

    public sealed record ColumnsConverted : ChangeRefusal;
}

// Why the engine's parser does not read a typed type or default as one.
public abstract record SyntaxProblem
{
    private SyntaxProblem()
    {
    }

    public sealed record Empty : SyntaxProblem;

    public sealed record TooLong(long Max) : SyntaxProblem;

    public sealed record Comment : SyntaxProblem;

    public sealed record Invalid : SyntaxProblem;

    // A backslash, which the engine reads differently per session.
    public sealed record SessionDependentBackslash : SyntaxProblem;
}

// Why a draft cannot be saved as it stands, for the app to word. A plan carrying one is a preview only, with no
// statements when the engine could not write the draft.
public abstract record SaveBlocker
{
    private SaveBlocker()
    {
    }

    // Code is the draft problem's stable code, Subject the column, index or key it names, UsedBy what still uses a
    // column the draft dropped.
    public sealed record Draft(string Code, string? Subject, IReadOnlyList<string> UsedBy) : SaveBlocker;

    public sealed record UnparsedDefault(string Column) : SaveBlocker;

    public sealed record InvalidNextAutoIncrement(ulong Maximum) : SaveBlocker;

    // Operation is the core's DdlOperation code.
    public sealed record Unsupported(string Operation) : SaveBlocker;

    public sealed record Refused(string Column, string Operation, ChangeRefusal Reason) : SaveBlocker;

    public sealed record InvalidType(string Column, SyntaxProblem Problem) : SaveBlocker;

    // An expression key or the predicate of a new index the engine's parser does not read as one expression.
    public sealed record InvalidIndexExpression(string Index, SyntaxProblem Problem) : SaveBlocker;

    // A default that has no SQL form in this engine.
    public sealed record UnwritableDefault(string Column) : SaveBlocker;

    public sealed record MissingCatalogDeclaration(string Column) : SaveBlocker;

    public sealed record UnsupportedReferentialAction(ReferentialAction Action) : SaveBlocker;

    public sealed record NoTableSource : SaveBlocker;

    public sealed record UnreplayableDependent(string Dependent) : SaveBlocker;
}

// One column's row: each change it takes, null where allowed, and how its typed type and default read.
public sealed record ColumnAbilities(
    ChangeRefusal? Rename,
    ChangeRefusal? Drop,
    ChangeRefusal? AlterType,
    ChangeRefusal? AlterNullability,
    ChangeRefusal? AlterDefault,
    ChangeRefusal? AlterPrimaryKey,
    ChangeRefusal? AlterAutoIncrement,
    ChangeRefusal? AlterComment,
    ChangeRefusal? AlterCollation,
    bool TakesCharacterSet,
    SyntaxProblem? TypeProblem,
    SyntaxProblem? DefaultProblem);

// What the designer may change in a draft. Columns and IndexRemovals follow the draft's order.
// NextAutoIncrementMaximum is null while the Next Auto Increment field has nothing to number.
public sealed record DesignerAbilities(
    bool NewTable,
    bool AddColumn,
    bool AddIndex,
    bool AddForeignKey,
    IReadOnlyList<ColumnAbilities> Columns,
    IReadOnlyList<ChangeRefusal?> IndexRemovals,
    ChangeRefusal? ForeignKeyRemoval,
    bool ExpressionIndexKeys,
    bool DescendingIndexKeys,
    bool PartialIndexes,
    bool ColumnCollations,
    bool TableOptions,
    bool CharacterSets,
    bool ColumnComments,
    bool ColumnDefaults,
    bool RequiredColumns,
    bool AutoIncrementOutsidePrimaryKey,
    bool DeclaredColumnOrder,
    IReadOnlyList<ReferentialAction> ReferentialActions,
    IReadOnlyList<ReferentialAction> UpdateActions,
    bool ReferencesOtherSchemas,
    string DefaultColumnType,
    IReadOnlyList<string> TypeSuggestions,
    ulong? NextAutoIncrementMaximum)
{
    // False where a key's ON UPDATE can only be the default, as on Oracle.
    public bool ChoosesUpdateAction => UpdateActions.Any(action => action != ReferentialAction.NoAction);
}

// The statements a plan runs, what it loses and whether it can be saved now. Blocked is set when the draft cannot be
// saved; the plan is a preview only then. StatementByStatement says a failure leaves the statements before it applied.
public sealed record DesignerPlan(
    IReadOnlyList<string> Statements,
    long Operations,
    IReadOnlyList<DestructiveChange> Destructive,
    string? SavedTableName,
    SaveBlocker? Blocked,
    SaveGate Gate,
    bool HasChanges,
    bool StatementByStatement)
{
    // Names this plan to RunAsync, so a plan replaced since is never the one written.
    internal ulong PlanId { get; init; }
}

public abstract record TableSaveOutcome
{
    private TableSaveOutcome()
    {
    }

    public sealed record Done : TableSaveOutcome
    {
        public static Done Instance { get; } = new();
    }

    // Nothing changed.
    public sealed record Failed(CoreError Error) : TableSaveOutcome;

    // The change may have landed in part or in full.
    public sealed record Unknown(CoreError Error) : TableSaveOutcome;
}

// One table's designer: the table as it was read and the plan ready to run. RunAsync writes the plan planned last, once.
public sealed class TableDesigner : IDisposable
{
    private readonly Native.TableDesigner _designer;

    internal TableDesigner(Native.TableDesigner designer) => _designer = designer;

    // The draft the app starts from: the table's columns, indexes, keys and options as the server defines them. Empty
    // for a new table.
    public TableDraft StartingDraft() => Designer.Draft(CoreCall.Run(() => _designer.StartingDraft()));

    // Column types the engine offers, for the type field's completion.
    public IReadOnlyList<string> TypeSuggestions() => CoreCall.Run(() => _designer.TypeSuggestions());

    // What each row and section of the draft may change now; cheap, so the app reads it after every edit.
    public DesignerAbilities Abilities(TableDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        return Designer.Abilities(CoreCall.Run(() => _designer.Abilities(Designer.Draft(draft))));
    }

    // Why the engine's parser does not read text typed as an index's expression key or predicate; null where it does.
    public SyntaxProblem? ExpressionProblem(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return CoreCall.Run(() => _designer.ExpressionProblem(text)) is { } problem ? Designer.Problem(problem) : null;
    }

    // The server's character sets with their collations; an engine that keeps none throws, and the draft stays editable.
    public async Task<IReadOnlyList<CharacterSet>> CharacterSetsAsync(CancellationToken cancellationToken = default)
    {
        var sets = await CoreCall.RunAsync(token => _designer.CharacterSets(token), cancellationToken).ConfigureAwait(false);
        return [.. sets.Select(set => new CharacterSet(set.Name, set.DefaultCollation, [.. set.Collations]))];
    }

    // The statements the draft would run, planned at the session's Safe Mode level now, with what the save loses.
    public DesignerPlan Plan(TableDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        return Designer.Plan(CoreCall.Run(() => _designer.Plan(Designer.Draft(draft))));
    }

    // Runs the plan, once, planned again on the connection that writes it. Confirmed says the gate's question was
    // answered; a draft a typed value blocks, another level than the one planned at, or another plan refuses first.
    public async Task<TableSaveOutcome> RunAsync(DesignerPlan plan, bool confirmed, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(plan);
        var id = plan.PlanId;
        var outcome = await CoreCall.RunAsync(token => _designer.Run(id, confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.TableSaveOutcome.Done => TableSaveOutcome.Done.Instance,
            Native.TableSaveOutcome.Failed failed => new TableSaveOutcome.Failed(Mapping.Error(failed.Error)),
            Native.TableSaveOutcome.Unknown unknown => new TableSaveOutcome.Unknown(Mapping.Error(unknown.Error)),
            _ => throw new InvalidOperationException("The core reported a save outcome this build does not know."),
        };
    }

    public void Dispose() => _designer.Dispose();
}

public sealed partial class DatabaseSession
{
    // Opens the designer for an existing table, read as the server defines it now; table null opens a new table in
    // schema (the connection's default schema when null).
    public async Task<TableDesigner> OpenTableDesignerAsync(
        TableName? table,
        string? schema = null,
        CancellationToken cancellationToken = default)
    {
        var native = table is null ? null : Mapping.Table(table);
        var designer = await CoreCall.RunAsync(token => Handle.OpenTableDesigner(native, schema, token), cancellationToken)
            .ConfigureAwait(false);
        return new TableDesigner(designer);
    }
}

internal static class Designer
{
    public static Native.TableDraftInput Draft(TableDraft draft) => new(
        draft.Schema,
        draft.Name,
        [.. draft.Columns.Select(Column)],
        [.. draft.Indexes.Select(Index)],
        [.. draft.ForeignKeys.Select(ForeignKey)],
        draft.Options is { } options
            ? new Native.TableOptionsInput(
                options.CharacterSet,
                options.Collation,
                options.ConvertsColumns,
                options.NextAutoIncrement is { } next ? checked((ulong)next) : null,
                options.NextAutoIncrementText)
            : null);

    public static TableDraft Draft(Native.TableDraftInput draft) => new(
        draft.Schema,
        draft.Name,
        [.. draft.Columns.Select(Column)],
        [.. draft.Indexes.Select(Index)],
        [.. draft.ForeignKeys.Select(ForeignKey)],
        draft.Options is { } options
            ? new DraftTableOptions(
                options.CharacterSet,
                options.Collation,
                options.ConvertsColumns,
                options.NextAutoIncrement is { } next ? Mapping.Count(next) : null)
            : null);

    public static DesignerPlan Plan(Native.TableDesignerPlan plan) => new(
        [.. plan.Statements],
        Mapping.Count(plan.Operations),
        [.. plan.Destructive.Select(Destructive)],
        plan.SavedTableName,
        plan.Blocked is { } blocked ? Blocker(blocked) : null,
        Mapping.Gate(plan.Gate),
        plan.HasChanges,
        plan.StatementByStatement)
    {
        PlanId = plan.PlanId,
    };

    public static DesignerAbilities Abilities(Native.DesignerAbilities abilities) => new(
        abilities.NewTable,
        abilities.AddColumn,
        abilities.AddIndex,
        abilities.AddForeignKey,
        [.. abilities.Columns.Select(ColumnAbilities)],
        [.. abilities.IndexRemovals.Select(Refusal)],
        Refusal(abilities.ForeignKeyRemoval),
        abilities.ExpressionIndexKeys,
        abilities.DescendingIndexKeys,
        abilities.PartialIndexes,
        abilities.ColumnCollations,
        abilities.TableOptions,
        abilities.CharacterSets,
        abilities.ColumnComments,
        abilities.ColumnDefaults,
        abilities.RequiredColumns,
        abilities.AutoIncrementOutsidePrimaryKey,
        abilities.DeclaredColumnOrder,
        [.. abilities.ReferentialActions.Select(Action)],
        [.. abilities.UpdateActions.Select(Action)],
        abilities.ReferencesOtherSchemas,
        abilities.DefaultColumnType,
        [.. abilities.TypeSuggestions],
        abilities.NextAutoIncrementMaximum);

    private static ColumnAbilities ColumnAbilities(Native.ColumnAbilities column) => new(
        Refusal(column.Rename),
        Refusal(column.Drop),
        Refusal(column.AlterType),
        Refusal(column.AlterNullability),
        Refusal(column.AlterDefault),
        Refusal(column.AlterPrimaryKey),
        Refusal(column.AlterAutoIncrement),
        Refusal(column.AlterComment),
        Refusal(column.AlterCollation),
        column.TakesCharacterSet,
        column.TypeProblem is { } type ? Problem(type) : null,
        column.DefaultProblem is { } value ? Problem(value) : null);

    private static ChangeRefusal? Refusal(Native.RefusalTag? refusal) => refusal switch
    {
        null => null,
        Native.RefusalTag.EngineUnsupported => ChangeRefusal.EngineUnsupported.Instance,
        Native.RefusalTag.KeyColumn => new ChangeRefusal.KeyColumn(),
        Native.RefusalTag.GeneratedColumn => new ChangeRefusal.GeneratedColumn(),
        Native.RefusalTag.IdentityColumn => new ChangeRefusal.IdentityColumn(),
        Native.RefusalTag.NotAnInteger => new ChangeRefusal.NotAnInteger(),
        Native.RefusalTag.AlwaysNumbered => new ChangeRefusal.AlwaysNumbered(),
        Native.RefusalTag.UnmodeledAttribute attribute => new ChangeRefusal.AttributeNotModeled(attribute.Attribute),
        Native.RefusalTag.ColumnInUse inUse => new ChangeRefusal.ColumnInUse([.. inUse.Users]),
        Native.RefusalTag.ReferencedByForeignKeys keys => new ChangeRefusal.ReferencedByForeignKeys([.. keys.Keys]),
        Native.RefusalTag.UnreadableDefinition => new ChangeRefusal.UnreadableDefinition(),
        Native.RefusalTag.UnseenDefault => new ChangeRefusal.UnseenDefault(),
        Native.RefusalTag.ConflictingAttribute attribute => new ChangeRefusal.AttributeConflicts(attribute.Attribute),
        Native.RefusalTag.NamesRenamedColumn renamed => new ChangeRefusal.NamesRenamedColumn(renamed.Column),
        Native.RefusalTag.InsertedByPosition triggers => new ChangeRefusal.InsertedByPosition([.. triggers.Triggers]),
        Native.RefusalTag.ColumnsConverted => new ChangeRefusal.ColumnsConverted(),
        _ => throw new InvalidOperationException("The core sent a refusal this build does not know."),
    };

    public static SyntaxProblem Problem(Native.SyntaxProblemTag problem) => problem switch
    {
        Native.SyntaxProblemTag.Empty => new SyntaxProblem.Empty(),
        Native.SyntaxProblemTag.TooLong tooLong => new SyntaxProblem.TooLong(Mapping.Count(tooLong.Max)),
        Native.SyntaxProblemTag.Comment => new SyntaxProblem.Comment(),
        Native.SyntaxProblemTag.Invalid => new SyntaxProblem.Invalid(),
        Native.SyntaxProblemTag.SessionDependentBackslash => new SyntaxProblem.SessionDependentBackslash(),
        _ => throw new InvalidOperationException("The core sent a syntax problem this build does not know."),
    };

    private static Native.DraftColumnInput Column(DraftColumn column) => new(
        column.OriginalName,
        column.Name,
        column.TypeText,
        column.Nullable,
        column.PrimaryKey,
        column.AutoIncrement,
        column.DefaultText,
        column.Comment,
        column.CharacterSet,
        column.Collation);

    private static DraftColumn Column(Native.DraftColumnInput column) => new(
        column.OriginalName,
        column.Name,
        column.TypeText,
        column.Nullable,
        column.PrimaryKey,
        column.AutoIncrement,
        column.DefaultText,
        column.Comment,
        column.CharacterSet,
        column.Collation);

    private static Native.IndexInput Index(DraftIndex index) => new(
        index.Name,
        [.. index.Keys.Select(Key)],
        index.Unique,
        index.Primary,
        index.Predicate);

    private static DraftIndex Index(Native.IndexInput index) => new(
        index.Name,
        [.. index.Keys.Select(Key)],
        index.Unique,
        index.Primary,
        index.Predicate);

    private static Native.IndexKeyInput Key(DraftIndexKey key) => key switch
    {
        DraftIndexKey.Column column => new Native.IndexKeyInput.Column(column.Name, column.Descending),
        DraftIndexKey.Expression expression => new Native.IndexKeyInput.Expression(expression.Sql, expression.Descending),
        _ => throw new ArgumentOutOfRangeException(nameof(key), key, "An index key the core does not know."),
    };

    private static DraftIndexKey Key(Native.IndexKeyInput key) => key switch
    {
        Native.IndexKeyInput.Column column => new DraftIndexKey.Column(column.Name, column.Descending),
        Native.IndexKeyInput.Expression expression => new DraftIndexKey.Expression(expression.Sql, expression.Descending),
        _ => throw new InvalidOperationException("The core sent an index key this build does not know."),
    };

    private static Native.ForeignKeyInput ForeignKey(DraftForeignKey key) => new(
        key.Name,
        [.. key.Columns],
        key.RefSchema,
        key.RefTable,
        [.. key.RefColumns],
        key.OnDelete is { } delete ? Action(delete) : null,
        key.OnUpdate is { } update ? Action(update) : null);

    private static DraftForeignKey ForeignKey(Native.ForeignKeyInput key) => new(
        key.Name,
        [.. key.Columns],
        key.RefSchema,
        key.RefTable,
        [.. key.RefColumns],
        key.OnDelete is { } delete ? Action(delete) : null,
        key.OnUpdate is { } update ? Action(update) : null);

    private static Native.ReferentialActionTag Action(ReferentialAction action) => action switch
    {
        ReferentialAction.Restrict => Native.ReferentialActionTag.Restrict,
        ReferentialAction.Cascade => Native.ReferentialActionTag.Cascade,
        ReferentialAction.SetNull => Native.ReferentialActionTag.SetNull,
        ReferentialAction.SetDefault => Native.ReferentialActionTag.SetDefault,
        _ => Native.ReferentialActionTag.NoAction,
    };

    private static ReferentialAction Action(Native.ReferentialActionTag action) => action switch
    {
        Native.ReferentialActionTag.Restrict => ReferentialAction.Restrict,
        Native.ReferentialActionTag.Cascade => ReferentialAction.Cascade,
        Native.ReferentialActionTag.SetNull => ReferentialAction.SetNull,
        Native.ReferentialActionTag.SetDefault => ReferentialAction.SetDefault,
        _ => ReferentialAction.NoAction,
    };

    internal static DestructiveChange Destructive(Native.DestructiveChangeTag change) => change switch
    {
        Native.DestructiveChangeTag.DropTable drop => new DestructiveChange.DropTable(drop.Table),
        Native.DestructiveChangeTag.RebuildTable rebuild =>
            new DestructiveChange.RebuildTable([.. rebuild.Recreated], rebuild.RenumbersRowids),
        Native.DestructiveChangeTag.DropColumn drop => new DestructiveChange.DropColumn(drop.Column),
        Native.DestructiveChangeTag.ChangeColumnType type =>
            new DestructiveChange.ChangeColumnType(type.Column, type.From, type.To),
        Native.DestructiveChangeTag.SetNotNull notNull => new DestructiveChange.SetNotNull(notNull.Column),
        Native.DestructiveChangeTag.ConvertCharacterSet => new DestructiveChange.ConvertCharacterSet(),
        Native.DestructiveChangeTag.ChangeColumnCharacterSet set =>
            new DestructiveChange.ChangeColumnCharacterSet(set.Column),
        Native.DestructiveChangeTag.DropIndex drop => new DestructiveChange.DropIndex(drop.Index),
        Native.DestructiveChangeTag.DropForeignKey drop => new DestructiveChange.DropForeignKey(drop.Key),
        _ => throw new InvalidOperationException("The core sent a destructive change this build does not know."),
    };

    internal static SaveBlocker Blocker(Native.SaveBlockerTag blocker) => blocker switch
    {
        Native.SaveBlockerTag.Draft draft => new SaveBlocker.Draft(draft.Code, draft.Subject, [.. draft.UsedBy]),
        Native.SaveBlockerTag.UnparsedDefault unparsed => new SaveBlocker.UnparsedDefault(unparsed.Column),
        Native.SaveBlockerTag.InvalidNextAutoIncrement next => new SaveBlocker.InvalidNextAutoIncrement(next.Maximum),
        Native.SaveBlockerTag.Unsupported unsupported => new SaveBlocker.Unsupported(unsupported.Operation),
        Native.SaveBlockerTag.Refused refused =>
            new SaveBlocker.Refused(refused.Column, refused.Operation, Refusal(refused.Reason)!),
        Native.SaveBlockerTag.InvalidType type => new SaveBlocker.InvalidType(type.Column, Problem(type.Problem)),
        Native.SaveBlockerTag.InvalidIndexExpression expression =>
            new SaveBlocker.InvalidIndexExpression(expression.Index, Problem(expression.Problem)),
        Native.SaveBlockerTag.UnwritableDefault unwritable => new SaveBlocker.UnwritableDefault(unwritable.Column),
        Native.SaveBlockerTag.MissingCatalogDeclaration missing =>
            new SaveBlocker.MissingCatalogDeclaration(missing.Column),
        Native.SaveBlockerTag.UnsupportedReferentialAction action =>
            new SaveBlocker.UnsupportedReferentialAction(Action(action.Action)),
        Native.SaveBlockerTag.NoTableSource => new SaveBlocker.NoTableSource(),
        Native.SaveBlockerTag.UnreplayableDependent dependent => new SaveBlocker.UnreplayableDependent(dependent.Object),
        _ => throw new InvalidOperationException("The core sent a save blocker this build does not know."),
    };
}
