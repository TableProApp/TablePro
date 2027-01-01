using TablePro.Interop;

namespace TablePro.App.Model;

// One table's designer in the core: the table as read, what a draft may change, its plan and the run.
public interface ITableDesigner : IDisposable
{
    TableDraft StartingDraft();

    DesignerAbilities Abilities(TableDraft draft);

    DesignerPlan Plan(TableDraft draft);

    Task<TableSaveOutcome> RunAsync(DesignerPlan plan, bool confirmed, CancellationToken cancellationToken);

    Task<IReadOnlyList<CharacterSet>> CharacterSetsAsync(CancellationToken cancellationToken);

    SyntaxProblem? ExpressionProblem(string text);
}

// What the designer shows and asks.
public interface ITableDesignView
{
    // The rows, their marks, what each may change or the plan changed.
    void ShowDesign();

    void ShowSaving(bool saving);

    // The gate's question: the statements, what they lose and whether a failure leaves part applied.
    Task<bool> ConfirmSaveAsync(DesignerPlan plan);

    Task ShowBlockedAsync(SaveBlocker blocker);

    // The connection is read only, by its own setting or its Safe Mode.
    Task ShowRefusedAsync();

    // The last save may have landed, so another waits for Discard to read the table again.
    Task ShowSaveWaitsAsync();

    Task ShowSaveFailedAsync(CoreError failure, bool incomplete);

    Task<bool> ConfirmDiscardAsync();

    // A Refresh would drop the draft. Without Save when offerSave is off, as after a save whose outcome is unknown.
    Task<SaveBeforeClose> AskSaveBeforeRefreshAsync(bool offerSave);
}

public enum DesignMark
{
    None,
    Added,
    Changed,
    Removed,
}

// A column of the draft as the list shows it; a removed one stays in the list, marked, until Discard or Restore.
public sealed class DesignColumn
{
    internal DesignColumn(DraftColumn? original, DraftColumn current)
    {
        Original = original;
        Current = current;
        NullableBeforeKey = current.Nullable;
    }

    public DraftColumn? Original { get; }

    public DraftColumn Current { get; internal set; }

    public bool IsRemoved { get; internal set; }

    public DesignMark Mark => DesignMarks.Of(Original, Current, IsRemoved, (a, b) => a == b);

    // What the engine takes for this column now; null while removed.
    public ColumnAbilities? Abilities { get; internal set; }

    // Given back when the column leaves the primary key, as joining it turned NULL off.
    internal bool NullableBeforeKey { get; set; }
}

public sealed class DesignIndex
{
    internal DesignIndex(DraftIndex? original, DraftIndex current)
    {
        Original = original;
        Current = current;
    }

    public DraftIndex? Original { get; }

    public DraftIndex Current { get; internal set; }

    public bool IsRemoved { get; internal set; }

    public DesignMark Mark => DesignMarks.Of(Original, Current, IsRemoved, DesignMarks.Same);

    // Why the index cannot be dropped; null where it can.
    public ChangeRefusal? Removal { get; internal set; }

    // The primary key's own index follows the columns' Primary Key flags, so it is never edited as an index.
    public bool IsPrimary => Current.Primary;
}

public sealed class DesignForeignKey
{
    internal DesignForeignKey(DraftForeignKey? original, DraftForeignKey current)
    {
        Original = original;
        Current = current;
    }

    public DraftForeignKey? Original { get; }

    public DraftForeignKey Current { get; internal set; }

    public bool IsRemoved { get; internal set; }

    public DesignMark Mark => DesignMarks.Of(Original, Current, IsRemoved, DesignMarks.Same);

    public ChangeRefusal? Removal { get; internal set; }
}

public static class DesignMarks
{
    internal static DesignMark Of<T>(T? original, T current, bool removed, Func<T, T, bool> same)
        where T : class
    {
        if (removed)
        {
            return DesignMark.Removed;
        }

        if (original is null)
        {
            return DesignMark.Added;
        }

        return same(original, current) ? DesignMark.None : DesignMark.Changed;
    }

    // A record compares its lists by reference, so the keys and columns are compared here by value.
    public static bool Same(DraftIndex left, DraftIndex right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        return left.Name == right.Name
            && left.Unique == right.Unique
            && left.Primary == right.Primary
            && left.Predicate == right.Predicate
            && left.Keys.SequenceEqual(right.Keys);
    }

    public static bool Same(DraftForeignKey left, DraftForeignKey right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        return left.Name == right.Name
            && left.RefSchema == right.RefSchema
            && left.RefTable == right.RefTable
            && left.OnDelete == right.OnDelete
            && left.OnUpdate == right.OnUpdate
            && left.Columns.SequenceEqual(right.Columns)
            && left.RefColumns.SequenceEqual(right.RefColumns);
    }
}

// A table's structure being edited, or a new table's, over the core's designer: each edit asks the core what the draft
// may change and what it would run, and Save runs that plan through Safe Mode (docs/decisions/0034-table-designer.md).
public sealed class TableDesign : IDisposable
{
    private readonly Func<CancellationToken, Task<ITableDesigner>> _open;
    private readonly ITableDesignView _view;
    private readonly List<DesignColumn> _columns = [];
    private readonly List<DesignIndex> _indexes = [];
    private readonly List<DesignForeignKey> _foreignKeys = [];
    private ITableDesigner _designer;
    private TableDraft _start;
    private int _reading;
    private Task<bool>? _saving;
    private bool _holding;
    private bool _disposed;

    private TableDesign(Func<CancellationToken, Task<ITableDesigner>> open, ITableDesignView view, ITableDesigner designer)
    {
        _open = open;
        _view = view;
        _designer = designer;
        _start = designer.StartingDraft();
        Name = _start.Name;
        Reset();
    }

    public string Name { get; private set; }

    public string? Schema => _start.Schema;

    public IReadOnlyList<DesignColumn> Columns => _columns;

    public IReadOnlyList<DesignIndex> Indexes => _indexes;

    public IReadOnlyList<DesignForeignKey> ForeignKeys => _foreignKeys;

    public DraftTableOptions? Options { get; private set; }

    // The field as typed; the core reads it against the numbered column.
    public string NextAutoIncrementText { get; private set; } = string.Empty;

    public DesignerAbilities Abilities { get; private set; } = null!;

    public DesignerPlan Plan { get; private set; } = null!;

    // Why the core could not read the draft at all, as when the connection went; the last plan stays shown.
    public CoreError? Failure { get; private set; }

    // Empty until read, and while the engine offers none or they could not be read.
    public IReadOnlyList<CharacterSet> CharacterSets { get; private set; } = [];

    public bool IsNewTable => Abilities.NewTable;

    public bool IsSaving { get; private set; }

    // The table is being read again, which drops the draft, so nothing is edited or saved meanwhile.
    public bool IsReading { get; private set; }

    // The last save may have landed, so a plan against the old definition waits for Discard to read it again.
    public bool SaveWaits { get; private set; }

    // A save's guard found the table changed since it was read, so Discard reads it again.
    public bool IsStale { get; private set; }

    public bool HasChanges => Plan.HasChanges || SaveWaits;

    public long PendingCount => Plan.Operations;

    public bool CanSave => Plan.HasChanges && CanEdit && !SaveWaits;

    public bool CanDiscard => HasChanges && CanEdit;

    public bool CanPreview => Plan.HasChanges && CanEdit;

    // A created table's tab takes this one's place, so its draft takes no more edits.
    public bool CanEdit => !IsSaving && !IsReading && !_holding && CreatedTable is null && !_disposed;

    // The table a new draft created, once its save landed; the workspace opens it in its place.
    public string? CreatedTable { get; private set; }

    // Asked before the change runs, as the tab holding other edits to the table needs; false holds the save.
    public Func<Task<bool>>? BeforeRun { get; set; }

    // Run once a change to an existing table landed, whichever command saved it, so the tab reads its rows again.
    public Func<Task>? AfterSave { get; set; }

    // The columns the last save renamed, by the name each had before, which a filter on the rows follows.
    public IReadOnlyDictionary<string, string> SavedRenames { get; private set; } = new Dictionary<string, string>();

    // Whether the server said the last save landed, rather than leaving its outcome to a later read of the table.
    public bool LastSaveLanded { get; private set; }

    public static async Task<TableDesign> OpenAsync(
        Func<CancellationToken, Task<ITableDesigner>> open,
        ITableDesignView view,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(open);
        ArgumentNullException.ThrowIfNull(view);
        var designer = await open(cancellationToken).ConfigureAwait(true);
        try
        {
            return new TableDesign(open, view, designer);
        }
        catch
        {
            designer.Dispose();
            throw;
        }
    }

    // The server's character sets, read apart from the definition; a failure leaves the pickers out.
    public async Task LoadCharacterSetsAsync(CancellationToken cancellationToken)
    {
        if (_disposed || !Abilities.CharacterSets || CharacterSets.Count > 0)
        {
            return;
        }

        try
        {
            CharacterSets = await _designer.CharacterSetsAsync(cancellationToken).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            CharacterSets = [];
        }

        if (!_disposed)
        {
            _view.ShowDesign();
        }
    }

    public TableDraft Draft() => new(
        _start.Schema,
        Name,
        [.. _columns.Where(column => !column.IsRemoved).Select(column => column.Current)],
        [.. _indexes.Where(index => !index.IsRemoved).Select(index => index.Current)],
        [.. _foreignKeys.Where(key => !key.IsRemoved).Select(key => key.Current)],
        Options is { } options
            ? options with { NextAutoIncrementText = NextAutoIncrementText }
            : null);

    public void SetName(string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        if (!CanEdit || name == Name)
        {
            return;
        }

        Name = name;
        Refresh();
    }

    public DesignColumn? AddColumn()
    {
        if (!CanEdit || !Abilities.AddColumn)
        {
            return null;
        }

        var column = new DesignColumn(
            null,
            new DraftColumn(
                null,
                PlaceholderName(),
                Abilities.DefaultColumnType,
                Nullable: true,
                PrimaryKey: false,
                AutoIncrement: false,
                DefaultText: string.Empty,
                Comment: null,
                CharacterSet: null,
                Collation: null));
        _columns.Add(column);
        Refresh();
        return column;
    }

    // A column the draft added goes; one the table has is marked, and Save drops it.
    public void RemoveColumn(DesignColumn column)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (!CanEdit || column.IsRemoved || !_columns.Contains(column) || column.Abilities?.Drop is not null)
        {
            return;
        }

        if (column.Original is null)
        {
            _columns.Remove(column);
        }
        else
        {
            column.IsRemoved = true;
        }

        Refresh();
    }

    public void RestoreColumn(DesignColumn column)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (!CanEdit || !column.IsRemoved)
        {
            return;
        }

        column.IsRemoved = false;
        Refresh();
    }

    // Only where the order reaches the server: a new table's CREATE lists its columns as the draft does, and the core
    // has no statement that moves a column an existing table has.
    public bool CanMove(DesignColumn column, int offset)
    {
        ArgumentNullException.ThrowIfNull(column);
        var index = _columns.IndexOf(column);
        var target = index + offset;
        return CanEdit
            && Abilities.NewTable
            && Abilities.DeclaredColumnOrder
            && index >= 0
            && target >= 0
            && target < _columns.Count;
    }

    public void Move(DesignColumn column, int offset)
    {
        if (!CanMove(column, offset))
        {
            return;
        }

        var index = _columns.IndexOf(column);
        _columns.RemoveAt(index);
        _columns.Insert(index + offset, column);
        Refresh();
    }

    public void SetColumnName(DesignColumn column, string name) =>
        Edit(column, column.Abilities?.Rename, draft => draft with { Name = name });

    public void SetColumnType(DesignColumn column, string type) =>
        Edit(column, column.Abilities?.AlterType, draft => draft with { TypeText = type });

    public void SetNullable(DesignColumn column, bool nullable)
    {
        ArgumentNullException.ThrowIfNull(column);
        // A key column takes no NULL on any engine.
        if (column.Current.PrimaryKey && nullable)
        {
            return;
        }

        if (Edit(column, column.Abilities?.AlterNullability, draft => draft with { Nullable = nullable }))
        {
            column.NullableBeforeKey = nullable;
        }
    }

    public void SetDefault(DesignColumn column, string text) =>
        Edit(column, column.Abilities?.AlterDefault, draft => draft with { DefaultText = text });

    public void SetComment(DesignColumn column, string text) =>
        Edit(column, column.Abilities?.AlterComment, draft => draft with { Comment = text.Length == 0 ? null : text });

    // A character set picked takes its default collation, as the server gives one named alone; null follows the table.
    public void SetCharacterSet(DesignColumn column, string? characterSet) =>
        Edit(column, column.Abilities?.AlterCollation, draft => draft with
        {
            CharacterSet = characterSet,
            Collation = characterSet is null ? null : DefaultCollation(characterSet),
        });

    public void SetCollation(DesignColumn column, string? collation) =>
        Edit(column, column.Abilities?.AlterCollation, draft => draft with { Collation = collation });

    // Joining the key turns NULL off, and leaving it gives back what it held before. Where the engine numbers only a
    // key column, numbering goes off with the key; where only a key column refuses NULL, a new column's NULL follows it.
    public void SetPrimaryKey(DesignColumn column, bool key)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (!CanEdit || column.IsRemoved || column.Abilities?.AlterPrimaryKey is not null || column.Current.PrimaryKey == key)
        {
            return;
        }

        var draft = column.Current with { PrimaryKey = key };
        if (column.Abilities?.AlterNullability is null)
        {
            if (key)
            {
                column.NullableBeforeKey = column.Current.Nullable;
                draft = draft with { Nullable = false };
            }
            else
            {
                draft = draft with { Nullable = column.NullableBeforeKey };
            }
        }
        else if (!Abilities.RequiredColumns && column.Original is null)
        {
            draft = draft with { Nullable = !key };
        }

        if (!key && !Abilities.AutoIncrementOutsidePrimaryKey)
        {
            draft = draft with { AutoIncrement = false };
        }

        column.Current = draft;
        Refresh();
    }

    // Where the engine numbers only a key column, numbering waits for the key.
    public bool CanNumber(DesignColumn column)
    {
        ArgumentNullException.ThrowIfNull(column);
        return column.Abilities?.AlterAutoIncrement is null
            && (Abilities.AutoIncrementOutsidePrimaryKey || column.Current.PrimaryKey);
    }

    public void SetAutoIncrement(DesignColumn column, bool numbered)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (numbered && !CanNumber(column))
        {
            return;
        }

        Edit(column, column.Abilities?.AlterAutoIncrement, draft => draft with { AutoIncrement = numbered });
    }

    public void AddIndex(DraftIndex index)
    {
        ArgumentNullException.ThrowIfNull(index);
        if (!CanEdit || !Abilities.AddIndex)
        {
            return;
        }

        _indexes.Add(new DesignIndex(null, index));
        Refresh();
    }

    // Only one the draft added: an index the table has would be dropped and made again from a record that keeps no
    // method, INCLUDE columns or storage, so it is removed and a new one added, each in the review.
    public bool CanEditIndex(DesignIndex index)
    {
        ArgumentNullException.ThrowIfNull(index);
        return CanEdit && !index.IsRemoved && !index.IsPrimary && index.Original is null;
    }

    public void ReplaceIndex(DesignIndex index, DraftIndex edited)
    {
        ArgumentNullException.ThrowIfNull(index);
        ArgumentNullException.ThrowIfNull(edited);
        if (!CanEditIndex(index))
        {
            return;
        }

        index.Current = edited;
        Refresh();
    }

    public void RemoveIndex(DesignIndex index)
    {
        ArgumentNullException.ThrowIfNull(index);
        if (!CanEdit || index.IsRemoved || index.IsPrimary || index.Removal is not null)
        {
            return;
        }

        if (index.Original is null)
        {
            _indexes.Remove(index);
        }
        else
        {
            index.IsRemoved = true;
        }

        Refresh();
    }

    public void RestoreIndex(DesignIndex index)
    {
        ArgumentNullException.ThrowIfNull(index);
        if (CanEdit && index.IsRemoved)
        {
            index.IsRemoved = false;
            Refresh();
        }
    }

    public void AddForeignKey(DraftForeignKey key)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (!CanEdit || !Abilities.AddForeignKey)
        {
            return;
        }

        _foreignKeys.Add(new DesignForeignKey(null, key));
        Refresh();
    }

    // As for an index: a key the table has keeps what the record does not carry, such as its deferral.
    public bool CanEditForeignKey(DesignForeignKey key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return CanEdit && !key.IsRemoved && key.Original is null;
    }

    public void ReplaceForeignKey(DesignForeignKey key, DraftForeignKey edited)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(edited);
        if (!CanEditForeignKey(key))
        {
            return;
        }

        key.Current = edited;
        Refresh();
    }

    public void RemoveForeignKey(DesignForeignKey key)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (!CanEdit || key.IsRemoved || key.Removal is not null)
        {
            return;
        }

        if (key.Original is null)
        {
            _foreignKeys.Remove(key);
        }
        else
        {
            key.IsRemoved = true;
        }

        Refresh();
    }

    public void RestoreForeignKey(DesignForeignKey key)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (CanEdit && key.IsRemoved)
        {
            key.IsRemoved = false;
            Refresh();
        }
    }

    // The names the draft's indexes or keys take, but `except`'s own, so a dialog can refuse one taken.
    public IReadOnlyList<string> IndexNames(DesignIndex? except = null) =>
        [.. _indexes.Where(index => index != except && !index.IsRemoved).Select(index => index.Current.Name)];

    public IReadOnlyList<string> ForeignKeyNames(DesignForeignKey? except = null) =>
        [.. _foreignKeys.Where(key => key != except && !key.IsRemoved).Select(key => key.Current.Name)];

    // The columns the draft keeps, in order, which an index or key picks from.
    public IReadOnlyList<string> ColumnNames() =>
        [.. _columns.Where(column => !column.IsRemoved).Select(column => column.Current.Name)];

    public void SetTableCharacterSet(string characterSet) => EditOptions(options => options with
    {
        CharacterSet = characterSet,
        Collation = DefaultCollation(characterSet) ?? options.Collation,
    });

    public void SetTableCollation(string collation) => EditOptions(options => options with { Collation = collation });

    public void SetConvertsColumns(bool converts) => EditOptions(options => options with { ConvertsColumns = converts });

    public void SetNextAutoIncrement(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (!CanEdit || Options is null || text == NextAutoIncrementText)
        {
            return;
        }

        NextAutoIncrementText = text;
        Refresh();
    }

    // Why text typed as an index's expression key or predicate is not one expression the engine reads; null where it is.
    // A designer the connection let go of says nothing, and the plan still refuses it.
    public SyntaxProblem? ExpressionProblem(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (_disposed)
        {
            return null;
        }

        try
        {
            return _designer.ExpressionProblem(text);
        }
        catch (TableProException)
        {
            return null;
        }
    }

    public string? DefaultCollation(string characterSet) =>
        CharacterSets.FirstOrDefault(set => set.Name == characterSet)?.DefaultCollation;

    // The collations a picker offers: the set's own, or every one the server lists while none is picked.
    public IReadOnlyList<string> Collations(string? characterSet) => characterSet is null
        ? [.. CharacterSets.SelectMany(set => set.Collations)]
        : CharacterSets.FirstOrDefault(set => set.Name == characterSet)?.Collations ?? [];

    // Asks before it drops the draft. After a save whose outcome is unknown, the table is read again.
    public async Task DiscardAsync()
    {
        if (!CanDiscard || !await _view.ConfirmDiscardAsync().ConfigureAwait(true))
        {
            return;
        }

        await DropDraftAsync().ConfigureAwait(true);
    }

    // Without asking: a Refresh or a close that the user already answered.
    public async Task DropDraftAsync()
    {
        if (IsSaving)
        {
            return;
        }

        if ((SaveWaits || IsStale) && !IsNewTable)
        {
            await ReloadAsync().ConfigureAwait(true);
            return;
        }

        ForgetDraft();
    }

    // Back to the table as last read, without reading it again.
    public void ForgetDraft()
    {
        SaveWaits = false;
        // A new table starts empty, so Discard keeps only the name typed, as on Linux.
        if (!IsNewTable)
        {
            Name = _start.Name;
        }

        var sets = CharacterSets;
        Reset();
        CharacterSets = sets;
        _view.ShowDesign();
    }

    // A Refresh the user asked for: Save goes on only once the draft landed, Don't save drops it, and Cancel or a save
    // that failed keeps it. False when the draft stays.
    public async Task<bool> RefreshAsync()
    {
        if (HasChanges)
        {
            switch (await _view.AskSaveBeforeRefreshAsync(CanSave).ConfigureAwait(true))
            {
                case SaveBeforeClose.Save:
                    if (!await SaveAsync().ConfigureAwait(true))
                    {
                        return false;
                    }

                    break;
                case SaveBeforeClose.DontSave:
                    break;
                default:
                    return false;
            }
        }

        await ReloadAsync().ConfigureAwait(true);
        return true;
    }

    // Reads the table as the server defines it now, dropping the draft. False when it could not be read.
    public async Task<bool> ReloadAsync()
    {
        if (IsSaving || IsReading || IsNewTable || _disposed)
        {
            return false;
        }

        // After a save whose outcome was unknown, the table read now says what landed, so the tab follows it too.
        var recovering = SaveWaits;
        IsReading = true;
        _view.ShowDesign();
        try
        {
            var read = await ReadAgainAsync().ConfigureAwait(true);
            if (read && recovering && !_disposed && AfterSave is { } after)
            {
                await after().ConfigureAwait(true);
            }

            return read;
        }
        finally
        {
            IsReading = false;
            if (!_disposed)
            {
                _view.ShowDesign();
            }
        }
    }

    private async Task<bool> ReadAgainAsync()
    {
        var reading = ++_reading;
        ITableDesigner designer;
        try
        {
            designer = await _open(CancellationToken.None).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            if (!_disposed)
            {
                Failure = exception.Error;
                _view.ShowDesign();
            }

            return false;
        }
        catch (Exception exception) when (exception is ObjectDisposedException or OperationCanceledException)
        {
            // The tab let go of its session while the table was read.
            return false;
        }

        if (reading != _reading || _disposed)
        {
            designer.Dispose();
            return false;
        }

        _designer.Dispose();
        _designer = designer;
        _start = designer.StartingDraft();
        Name = _start.Name;
        SaveWaits = false;
        IsStale = false;
        var sets = CharacterSets;
        Reset();
        CharacterSets = sets;
        _view.ShowDesign();
        return true;
    }

    public DesignerPlan PlanNow()
    {
        Refresh();
        return Plan;
    }

    // True once the change landed. A draft that cannot be saved says why; the gate's question comes before the run.
    public Task<bool> SaveAsync(CancellationToken cancellationToken = default)
    {
        if (_saving is { IsCompleted: false })
        {
            return Task.FromResult(false);
        }

        var saving = SaveOnceAsync(cancellationToken);
        _saving = saving;
        return saving;
    }

    // A close waits for a save in flight, so what it left is asked about after, never disposed of halfway.
    public async Task SettleAsync()
    {
        if (_saving is { } saving)
        {
            await saving.ConfigureAwait(true);
        }
    }

    private async Task<bool> SaveOnceAsync(CancellationToken cancellationToken)
    {
        if (IsSaving || IsReading || _disposed)
        {
            return false;
        }

        if (CreatedTable is not null)
        {
            return true;
        }

        if (SaveWaits)
        {
            await _view.ShowSaveWaitsAsync().ConfigureAwait(true);
            return false;
        }

        // Held from the plan to the end, so an edit while the rows are saved first or a question is open never replaces
        // the plan this save runs.
        _holding = true;
        _view.ShowDesign();
        try
        {
            return await SaveHeldAsync(cancellationToken).ConfigureAwait(true);
        }
        finally
        {
            _holding = false;
            if (!_disposed)
            {
                _view.ShowDesign();
            }
        }
    }

    private async Task<bool> SaveHeldAsync(CancellationToken cancellationToken)
    {
        var plan = PlanNow();
        if (Failure is { } failure)
        {
            await _view.ShowSaveFailedAsync(failure, incomplete: false).ConfigureAwait(true);
            return false;
        }

        if (plan.Blocked is { } blocker)
        {
            await _view.ShowBlockedAsync(blocker).ConfigureAwait(true);
            return false;
        }

        if (!plan.HasChanges)
        {
            return true;
        }

        if (plan.Gate == SaveGate.Refuse)
        {
            await _view.ShowRefusedAsync().ConfigureAwait(true);
            return false;
        }

        if (BeforeRun is { } before && !await before().ConfigureAwait(true))
        {
            return false;
        }

        if (plan.Gate == SaveGate.Confirm && !await _view.ConfirmSaveAsync(plan).ConfigureAwait(true))
        {
            return false;
        }

        IsSaving = true;
        _view.ShowSaving(true);
        SavedRenames = _columns
            .Where(column => !column.IsRemoved && column.Current.OriginalName is { } before && before != column.Current.Name)
            .ToDictionary(column => column.Current.OriginalName!, column => column.Current.Name, StringComparer.Ordinal);
        TableSaveOutcome outcome;
        try
        {
            outcome = await RunAsync(plan, cancellationToken).ConfigureAwait(true);
            LastSaveLanded = outcome is TableSaveOutcome.Done;
            // Still busy while the table and the tab's rows are read again, so nothing typed meanwhile is dropped.
            if (outcome is TableSaveOutcome.Done && !IsNewTable && !_disposed)
            {
                // The plan's statements ran, so a draft left against the old definition would run them again.
                if (!await ReadAgainAsync().ConfigureAwait(true))
                {
                    SaveWaits = true;
                    Refresh();
                }

                if (AfterSave is { } after && !_disposed)
                {
                    await after().ConfigureAwait(true);
                }
            }

            // A change that may have landed in part leaves the rows on columns that may be gone, so they are read too.
            if (outcome is TableSaveOutcome.Unknown && !IsNewTable && !_disposed && AfterSave is { } unsure)
            {
                // Held first, so the tab follows no part of the draft the server may not have.
                SaveWaits = true;
                await unsure().ConfigureAwait(true);
            }
        }
        catch (ObjectDisposedException)
        {
            // The tab closed under the save; nothing is left to show what it did.
            return false;
        }
        finally
        {
            IsSaving = false;
            if (!_disposed)
            {
                _view.ShowSaving(false);
            }
        }

        if (_disposed)
        {
            return outcome is TableSaveOutcome.Done;
        }

        switch (outcome)
        {
            case TableSaveOutcome.Failed failed:
                IsStale = failed.Error.Codes.Contains(TableChangedCode);
                Refresh();
                await _view.ShowSaveFailedAsync(failed.Error, incomplete: false).ConfigureAwait(true);
                return false;
            case TableSaveOutcome.Unknown unknown:
                SaveWaits = true;
                Refresh();
                await _view.ShowSaveFailedAsync(unknown.Error, incomplete: true).ConfigureAwait(true);
                return false;
        }

        if (IsNewTable)
        {
            CreatedTable = plan.SavedTableName ?? Name.Trim();
            _view.ShowDesign();
        }

        return true;
    }

    // What the run refused or stopped on is its outcome, so only the run's own exceptions are read so.
    private async Task<TableSaveOutcome> RunAsync(DesignerPlan plan, CancellationToken cancellationToken)
    {
        try
        {
            return await _designer.RunAsync(plan, confirmed: true, cancellationToken).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            return new TableSaveOutcome.Failed(exception.Error);
        }
        catch (OperationCanceledException)
        {
            return new TableSaveOutcome.Unknown(Cancelled);
        }
    }

    public void Dispose()
    {
        _disposed = true;
        _designer.Dispose();
    }

    // Something else in the tab read the table again, so a clean design reads it too and Discard does for a draft.
    public void MarkStale()
    {
        if (!_disposed && !IsNewTable)
        {
            IsStale = true;
        }
    }

    // The code a save's guard fails with when the table changed after it was read.
    public const string TableChangedCode = "driver.row_guard_failed";

    private static readonly CoreError Cancelled = new("cancelled", ["cancelled"], "The save was stopped.", null, null);

    private bool Edit(DesignColumn column, ChangeRefusal? refusal, Func<DraftColumn, DraftColumn> edit)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (!CanEdit || column.IsRemoved || refusal is not null || !_columns.Contains(column))
        {
            return false;
        }

        var edited = edit(column.Current);
        if (edited == column.Current)
        {
            return false;
        }

        column.Current = edited;
        Refresh();
        return true;
    }

    private void EditOptions(Func<DraftTableOptions, DraftTableOptions> edit)
    {
        if (!CanEdit || Options is not { } options || !Abilities.TableOptions)
        {
            return;
        }

        var edited = edit(options);
        if (edited == options)
        {
            return;
        }

        Options = edited;
        Refresh();
    }

    private void Reset()
    {
        _columns.Clear();
        _indexes.Clear();
        _foreignKeys.Clear();
        _columns.AddRange(_start.Columns.Select(column => new DesignColumn(column, column)));
        _indexes.AddRange(_start.Indexes.Select(index => new DesignIndex(index, index)));
        _foreignKeys.AddRange(_start.ForeignKeys.Select(key => new DesignForeignKey(key, key)));
        Options = _start.Options;
        NextAutoIncrementText = _start.Options?.NextAutoIncrement?.ToString(System.Globalization.CultureInfo.InvariantCulture)
            ?? string.Empty;
        CharacterSets = [];
        Refresh(show: false);
    }

    // Every edit asks the core again, since what a column may change follows its type and the key it is in.
    private void Refresh(bool show = true)
    {
        if (_disposed)
        {
            return;
        }

        var draft = Draft();
        try
        {
            var abilities = _designer.Abilities(draft);
            Plan = _designer.Plan(draft);
            Abilities = abilities;
            Failure = null;
        }
        catch (TableProException exception)
        {
            Failure = exception.Error;
            if (Abilities is null)
            {
                throw;
            }
        }

        var kept = _columns.Where(column => !column.IsRemoved).ToList();
        foreach (var column in _columns)
        {
            var at = kept.IndexOf(column);
            column.Abilities = at >= 0 && at < Abilities.Columns.Count ? Abilities.Columns[at] : null;
        }

        var keptIndexes = _indexes.Where(index => !index.IsRemoved).ToList();
        foreach (var index in _indexes)
        {
            var at = keptIndexes.IndexOf(index);
            // A removed index is restored as it was, which the engine allowed when it went.
            index.Removal = at >= 0 && at < Abilities.IndexRemovals.Count ? Abilities.IndexRemovals[at] : null;
        }

        foreach (var key in _foreignKeys)
        {
            key.Removal = key.Original is null ? null : Abilities.ForeignKeyRemoval;
        }

        if (show)
        {
            _view.ShowDesign();
        }
    }

    // column_N with the first N no column of the draft is named, as the Linux app names it.
    private string PlaceholderName()
    {
        for (var n = 1; ; n++)
        {
            var candidate = string.Create(System.Globalization.CultureInfo.InvariantCulture, $"column_{n}");
            if (!_columns.Any(column => string.Equals(column.Current.Name, candidate, StringComparison.OrdinalIgnoreCase)))
            {
                return candidate;
            }
        }
    }
}
