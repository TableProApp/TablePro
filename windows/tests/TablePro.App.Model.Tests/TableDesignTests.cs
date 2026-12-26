using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableDesignTests
{
    [Fact]
    public async Task TheTableAsReadShowsNoMarkAndNothingToSave()
    {
        var (design, _, _) = await OpenAsync();

        Assert.Equal(["id", "name"], design.Columns.Select(column => column.Current.Name));
        Assert.All(design.Columns, column => Assert.Equal(DesignMark.None, column.Mark));
        Assert.False(design.HasChanges);
        Assert.False(design.CanSave);
    }

    [Fact]
    public async Task AnEditMarksItsColumnAndReachesThePlan()
    {
        var (design, designer, _) = await OpenAsync();

        design.SetColumnName(design.Columns[1], "title");

        Assert.Equal(DesignMark.Changed, design.Columns[1].Mark);
        Assert.Equal("title", designer.Planned.Columns[1].Name);
        Assert.True(design.HasChanges);
        Assert.Equal(1, design.PendingCount);
    }

    [Fact]
    public async Task AddedColumnsTakeTheNextFreePlaceholderAndTheEngineType()
    {
        var (design, _, _) = await OpenAsync();

        var first = design.AddColumn();
        var second = design.AddColumn();

        Assert.Equal("column_1", first!.Current.Name);
        Assert.Equal("column_2", second!.Current.Name);
        Assert.Equal("TEXT", first.Current.TypeText);
        Assert.Equal(DesignMark.Added, first.Mark);
    }

    [Fact]
    public async Task ARemovedColumnStaysMarkedUntilRestoredAndAnAddedOneGoes()
    {
        var (design, designer, _) = await OpenAsync();
        var added = design.AddColumn()!;

        design.RemoveColumn(added);
        design.RemoveColumn(design.Columns[1]);

        Assert.Equal(2, design.Columns.Count);
        Assert.Equal(DesignMark.Removed, design.Columns[1].Mark);
        Assert.Equal(["id"], designer.Planned.Columns.Select(column => column.Name));

        design.RestoreColumn(design.Columns[1]);

        Assert.Equal(DesignMark.None, design.Columns[1].Mark);
        Assert.False(design.HasChanges);
    }

    [Fact]
    public async Task JoiningTheKeyTurnsNullOffAndLeavingItGivesItBack()
    {
        var (design, _, _) = await OpenAsync();
        var name = design.Columns[1];
        Assert.True(name.Current.Nullable);

        design.SetPrimaryKey(name, key: true);
        Assert.False(name.Current.Nullable);

        design.SetPrimaryKey(name, key: false);
        Assert.True(name.Current.Nullable);
    }

    [Fact]
    public async Task NumberingGoesOffWithTheKeyWhereOnlyAKeyColumnNumbers()
    {
        var designer = new FakeTableDesigner(People()) { NumbersOutsideKey = false };
        var (design, _, _) = await OpenAsync(designer);
        var id = design.Columns[0];

        Assert.False(design.CanNumber(design.Columns[1]));
        design.SetAutoIncrement(id, numbered: true);
        Assert.True(id.Current.AutoIncrement);

        design.SetPrimaryKey(id, key: false);

        Assert.False(id.Current.AutoIncrement);
    }

    [Fact]
    public async Task AChangeTheEngineRefusesIsNotMade()
    {
        var designer = new FakeTableDesigner(People()) { RefusesRename = true };
        var (design, _, _) = await OpenAsync(designer);

        design.SetColumnName(design.Columns[1], "title");

        Assert.Equal("name", design.Columns[1].Current.Name);
        Assert.False(design.HasChanges);
    }

    [Fact]
    public async Task OnlyANewTableMovesItsColumns()
    {
        var (existing, _, _) = await OpenAsync();
        Assert.False(existing.CanMove(existing.Columns[1], -1));

        var fresh = new FakeTableDesigner(new TableDraft(null, string.Empty, [], [], [], null), newTable: true);
        var (design, _, _) = await OpenAsync(fresh);
        var first = design.AddColumn()!;
        var second = design.AddColumn()!;

        Assert.False(design.CanMove(first, -1));
        design.Move(second, -1);

        Assert.Equal(new[] { second, first }, design.Columns);
    }

    [Fact]
    public async Task ASaveTheGateAsksAboutRunsOnlyOnceAnswered()
    {
        var designer = new FakeTableDesigner(People()) { Gate = SaveGate.Confirm };
        var (design, _, view) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");

        view.Confirms = false;
        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.Equal(0, designer.Runs);

        view.Confirms = true;
        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal(1, designer.Runs);
        Assert.Equal(2, view.Confirmations);
        Assert.Equal(2, designer.Opens);
        Assert.Equal("title", design.Columns[1].Current.Name);
        Assert.Equal(DesignMark.None, design.Columns[1].Mark);
        Assert.False(design.HasChanges);
    }

    [Fact]
    public async Task ASaveTheGateRunsGoesStraightThrough()
    {
        var (design, designer, view) = await OpenAsync();
        design.AddColumn();

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal(0, view.Confirmations);
        Assert.Equal(1, designer.Runs);
    }

    [Fact]
    public async Task ABlockedDraftSaysWhyAndRunsNothing()
    {
        var (design, designer, view) = await OpenAsync();
        design.SetColumnName(design.Columns[1], string.Empty);

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));

        var blocked = Assert.IsType<SaveBlocker.Draft>(view.Blocked);
        Assert.Equal("draft.empty_column_name", blocked.Code);
        Assert.Equal(0, designer.Runs);
    }

    [Fact]
    public async Task AReadOnlyConnectionRefusesTheSave()
    {
        var designer = new FakeTableDesigner(People()) { Gate = SaveGate.Refuse };
        var (design, _, view) = await OpenAsync(designer);
        design.AddColumn();

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal(1, view.Refusals);
        Assert.Equal(0, designer.Runs);
    }

    [Fact]
    public async Task AFailedSaveKeepsTheDraft()
    {
        var designer = new FakeTableDesigner(People())
        {
            Outcome = new TableSaveOutcome.Failed(Error("driver.server")),
        };
        var (design, _, view) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal(("driver.server", false), view.Failure);
        Assert.Equal("title", design.Columns[1].Current.Name);
        Assert.True(design.CanSave);
    }

    [Fact]
    public async Task ARefreshSavesOrDropsTheDraftFirstAndGoesOnOnlyThen()
    {
        var (design, designer, view) = await OpenAsync();

        // Nothing to lose, so nothing to ask.
        Assert.True(await design.RefreshAsync());
        Assert.Empty(view.RefreshesAsked);
        Assert.Equal(2, designer.Opens);
        design.SetColumnName(design.Columns[1], "title");

        Assert.False(await design.RefreshAsync());
        view.RefreshAnswer = SaveBeforeClose.Save;
        designer.Outcome = new TableSaveOutcome.Failed(Error("driver.syntax"));
        Assert.False(await design.RefreshAsync());

        Assert.Equal(1, designer.Runs);
        Assert.Equal(2, designer.Opens);
        Assert.True(design.HasChanges);
        Assert.Equal("title", design.Columns[1].Current.Name);

        designer.Outcome = TableSaveOutcome.Done.Instance;
        Assert.True(await design.RefreshAsync());

        Assert.Equal(2, designer.Runs);
        Assert.False(design.HasChanges);
        Assert.Equal("title", design.Columns[1].Current.Name);

        design.SetColumnName(design.Columns[1], "label");
        view.RefreshAnswer = SaveBeforeClose.DontSave;
        Assert.True(await design.RefreshAsync());

        Assert.Equal(2, designer.Runs);
        Assert.False(design.HasChanges);
        Assert.Equal("title", design.Columns[1].Current.Name);
        Assert.Equal<bool>([true, true, true, true], view.RefreshesAsked);
    }

    [Fact]
    public async Task AnUnknownOutcomeHoldsTheNextSaveUntilDiscardReadsTheTableAgain()
    {
        var designer = new FakeTableDesigner(People())
        {
            Outcome = new TableSaveOutcome.Unknown(Error("driver.connection_lost")),
        };
        var (design, _, view) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.Equal(("driver.connection_lost", true), view.Failure);
        Assert.True(design.SaveWaits);
        Assert.False(design.CanSave);
        Assert.True(design.CanDiscard);

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.Equal(1, view.Waits);
        Assert.Equal(1, designer.Runs);

        await design.DiscardAsync();

        Assert.Equal(2, designer.Opens);
        Assert.False(design.SaveWaits);
        Assert.Equal("name", design.Columns[1].Current.Name);
    }

    [Fact]
    public async Task ANewTableSavedNamesTheTableItCreated()
    {
        var fresh = new FakeTableDesigner(new TableDraft(null, string.Empty, [], [], [], null), newTable: true);
        var (design, _, _) = await OpenAsync(fresh);
        design.SetName(" gadgets ");
        design.AddColumn();

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal("gadgets", design.CreatedTable);
        Assert.Equal(1, fresh.Opens);
    }

    [Fact]
    public async Task AnIndexTheTableHasIsRemovedNotEditedAndADraftedOneIsEdited()
    {
        var people = People() with
        {
            Indexes = [new DraftIndex("by_name", [new DraftIndexKey.Column("name", false)], false, false, null)],
        };
        var (design, _, _) = await OpenAsync(new FakeTableDesigner(people));
        var kept = design.Indexes[0];

        design.ReplaceIndex(kept, kept.Current with { Unique = true });
        design.AddIndex(new DraftIndex("by_id", [new DraftIndexKey.Column("id", false)], false, false, null));
        var drafted = design.Indexes[1];
        design.ReplaceIndex(drafted, drafted.Current with { Unique = true });
        design.RemoveIndex(kept);

        Assert.False(kept.Current.Unique);
        Assert.Equal(DesignMark.Removed, kept.Mark);
        Assert.True(drafted.Current.Unique);
        Assert.Equal(DesignMark.Added, drafted.Mark);
        Assert.True(design.CanEditIndex(drafted));
    }

    [Fact]
    public async Task TheNextAutoIncrementAsTypedReachesTheCore()
    {
        var people = People() with { Options = new DraftTableOptions("utf8mb4", "utf8mb4_bin", false, 10) };
        var (design, designer, _) = await OpenAsync(new FakeTableDesigner(people) { TableOptions = true });

        Assert.Equal("10", design.NextAutoIncrementText);
        design.SetNextAutoIncrement("42");

        Assert.Equal("42", designer.Planned.Options!.NextAutoIncrementText);
    }

    [Fact]
    public async Task ATableChangedBeforeTheSaveIsReadAgainOnDiscard()
    {
        var designer = new FakeTableDesigner(People())
        {
            Outcome = new TableSaveOutcome.Failed(Error(TableDesign.TableChangedCode)),
        };
        var (design, _, _) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.True(design.IsStale);

        await design.DiscardAsync();

        Assert.Equal(2, designer.Opens);
        Assert.False(design.IsStale);
        Assert.Equal("name", design.Columns[1].Current.Name);
    }

    [Fact]
    public async Task ASaveWhoseTableCannotBeReadAgainHoldsTheNextSave()
    {
        var designer = new FakeTableDesigner(People());
        var (design, _, _) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");
        designer.OpenFailure = Error("driver.connection_lost");

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.True(design.SaveWaits);
        Assert.False(design.CanSave);
        Assert.Equal(1, designer.Runs);
    }

    [Fact]
    public async Task ACreatedTableTakesNoMoreEditsOrSaves()
    {
        var fresh = new FakeTableDesigner(new TableDraft(null, string.Empty, [], [], [], null), newTable: true);
        var (design, _, _) = await OpenAsync(fresh);
        design.SetName("gadgets");
        design.AddColumn();

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal(1, fresh.Runs);
        Assert.False(design.CanEdit);
        Assert.False(design.CanSave);
        Assert.Null(design.AddColumn());
    }

    [Fact]
    public async Task ASecondSaveWhileOneRunsDoesNothingAndAClosingTabWaitsForIt()
    {
        var running = new TaskCompletionSource<TableSaveOutcome>();
        var designer = new FakeTableDesigner(People()) { Running = running.Task };
        var (design, _, _) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");

        var first = design.SaveAsync(TestContext.Current.CancellationToken);
        var second = await design.SaveAsync(TestContext.Current.CancellationToken);
        var settled = design.SettleAsync();

        Assert.False(second);
        Assert.False(settled.IsCompleted);
        running.SetResult(TableSaveOutcome.Done.Instance);
        await settled;
        Assert.True(await first);
        Assert.Equal(1, designer.Runs);
    }

    [Fact]
    public async Task ADisposedDesignIgnoresTheSaveThatOutlivedIt()
    {
        var running = new TaskCompletionSource<TableSaveOutcome>();
        var designer = new FakeTableDesigner(People()) { Running = running.Task };
        var (design, _, view) = await OpenAsync(designer);
        design.SetColumnName(design.Columns[1], "title");

        var saving = design.SaveAsync(TestContext.Current.CancellationToken);
        design.Dispose();
        running.SetResult(new TableSaveOutcome.Failed(Error("driver.server")));

        Assert.False(await saving);
        Assert.Null(view.Failure);
        Assert.Equal(1, designer.Opens);
    }

    [Fact]
    public async Task NothingIsEditedOrSavedWhileTheTableIsReadAgain()
    {
        var designer = new FakeTableDesigner(People());
        var (design, _, _) = await OpenAsync(designer);
        var read = new TaskCompletionSource();
        designer.OpenGate = read.Task;

        var reloading = design.ReloadAsync();
        design.SetColumnName(design.Columns[1], "title");
        var saved = await design.SaveAsync(TestContext.Current.CancellationToken);

        Assert.True(design.IsReading);
        Assert.False(design.CanEdit);
        Assert.False(saved);
        Assert.Equal("name", design.Columns[1].Current.Name);
        read.SetResult();
        Assert.True(await reloading);
        Assert.True(design.CanEdit);
        Assert.Equal(0, designer.Runs);
    }

    [Fact]
    public async Task AnExpressionIsReadByTheCoreUntilTheDesignGoes()
    {
        var (design, _, _) = await OpenAsync();

        Assert.IsType<SyntaxProblem.Invalid>(design.ExpressionProblem("1=1; DROP TABLE people"));
        Assert.Null(design.ExpressionProblem("name IS NOT NULL"));
        design.Dispose();
        Assert.Null(design.ExpressionProblem("1=1; DROP TABLE people"));
    }

    [Fact]
    public async Task OnUpdateIsAChoiceOnlyWhereTheEngineTakesAnAction()
    {
        var (design, _, _) = await OpenAsync();
        var (oracle, _, _) = await OpenAsync(new FakeTableDesigner(People()) { UpdateActions = [ReferentialAction.NoAction] });

        Assert.True(design.Abilities.ChoosesUpdateAction);
        Assert.False(oracle.Abilities.ChoosesUpdateAction);
    }

    private static TableDraft People() => new(
        null,
        "people",
        [
            new DraftColumn("id", "id", "INTEGER", false, true, false, string.Empty, null, null, null),
            new DraftColumn("name", "name", "TEXT", true, false, false, string.Empty, null, null, null),
        ],
        [],
        [],
        null);

    private static CoreError Error(string code) => new(code, [code], code, null, null);

    private static async Task<(TableDesign Design, FakeTableDesigner Designer, FakeDesignView View)> OpenAsync(
        FakeTableDesigner? designer = null)
    {
        designer ??= new FakeTableDesigner(People());
        var view = new FakeDesignView();
        var design = await TableDesign.OpenAsync(
            async _ =>
            {
                if (designer.OpenGate is { } gate)
                {
                    await gate.ConfigureAwait(true);
                }

                return designer.OpenFailure is { } failure
                    ? throw new TableProException(failure)
                    : (ITableDesigner)designer.Open();
            },
            view,
            TestContext.Current.CancellationToken);
        return (design, designer, view);
    }
}

// Plans by comparing the draft with the table as read; a save that lands makes the draft the table.
internal sealed class FakeTableDesigner(TableDraft start, bool newTable = false) : ITableDesigner
{
    private TableDraft _start = start;

    public SaveGate Gate { get; set; } = SaveGate.Run;

    public bool NumbersOutsideKey { get; set; } = true;

    public bool RefusesRename { get; set; }

    public IReadOnlyList<ReferentialAction> UpdateActions { get; set; } =
        [ReferentialAction.NoAction, ReferentialAction.Cascade];

    public bool TableOptions { get; set; }

    public TableSaveOutcome Outcome { get; set; } = TableSaveOutcome.Done.Instance;

    // A run that ends when the test says, with the outcome it is given.
    public Task<TableSaveOutcome>? Running { get; set; }

    // Set, every later open of the table fails with it.
    public CoreError? OpenFailure { get; set; }

    // Set, every later open of the table waits for it.
    public Task? OpenGate { get; set; }

    public TableDraft Planned { get; private set; } = start;

    public int Runs { get; private set; }

    public int Opens { get; private set; }

    public FakeTableDesigner Open()
    {
        Opens++;
        return this;
    }

    public TableDraft StartingDraft() => _start;

    // The server took the draft after all, as a save whose outcome was unknown may have.
    public void Lands(TableDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        _start = draft with { Columns = [.. draft.Columns.Select(column => column with { OriginalName = column.Name })] };
    }

    public DesignerAbilities Abilities(TableDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        var columns = draft.Columns.Select(column => new ColumnAbilities(
            RefusesRename && column.OriginalName is not null ? ChangeRefusal.EngineUnsupported.Instance : null,
            null, null, null, null, null, null, null, null,
            TakesCharacterSet: false,
            TypeProblem: null,
            DefaultProblem: null)).ToList();
        return new DesignerAbilities(
            newTable, true, true, true, columns, [.. draft.Indexes.Select(_ => (ChangeRefusal?)null)], null,
            false, true, false, false, TableOptions, false, true, true, true, NumbersOutsideKey, true,
            [ReferentialAction.NoAction, ReferentialAction.Cascade], UpdateActions, false, "TEXT", ["INTEGER", "TEXT"],
            TableOptions ? 127UL : null);
    }

    public DesignerPlan Plan(TableDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        Planned = draft;
        var changed = newTable ? draft.Columns.Count > 0 : !SameDraft(draft, _start);
        SaveBlocker? blocked = draft.Columns.Any(column => column.Name.Length == 0)
            ? new SaveBlocker.Draft("draft.empty_column_name", null, [])
            : null;
        return new DesignerPlan(
            changed ? ["ALTER TABLE people"] : [],
            changed ? 1 : 0,
            [],
            newTable ? draft.Name.Trim() : null,
            blocked,
            Gate,
            changed,
            false);
    }

    public async Task<TableSaveOutcome> RunAsync(DesignerPlan plan, bool confirmed, CancellationToken cancellationToken)
    {
        Runs++;
        var outcome = Running is { } running ? await running.ConfigureAwait(true) : Outcome;
        if (outcome is TableSaveOutcome.Done)
        {
            _start = Planned with
            {
                Columns = [.. Planned.Columns.Select(column => column with { OriginalName = column.Name })],
            };
        }

        return outcome;
    }

    public Task<IReadOnlyList<CharacterSet>> CharacterSetsAsync(CancellationToken cancellationToken) =>
        Task.FromResult<IReadOnlyList<CharacterSet>>([]);

    public SyntaxProblem? ExpressionProblem(string text) =>
        text.Contains(';', StringComparison.Ordinal) ? new SyntaxProblem.Invalid() : null;

    public void Dispose()
    {
    }

    private static bool SameDraft(TableDraft left, TableDraft right) =>
        left.Name == right.Name
        && left.Columns.SequenceEqual(right.Columns)
        && left.Indexes.Count == right.Indexes.Count
        && left.Indexes.Zip(right.Indexes).All(pair => DesignMarks.Same(pair.First, pair.Second))
        && left.ForeignKeys.Count == right.ForeignKeys.Count
        && left.Options?.NextAutoIncrementText == right.Options?.NextAutoIncrementText;
}

internal sealed class FakeDesignView : ITableDesignView
{
    public bool Confirms { get; set; } = true;

    public int Confirmations { get; private set; }

    public SaveBlocker? Blocked { get; private set; }

    public int Refusals { get; private set; }

    public int Waits { get; private set; }

    public (string Code, bool Incomplete)? Failure { get; private set; }

    public void ShowDesign()
    {
    }

    public void ShowSaving(bool saving)
    {
    }

    public Task<bool> ConfirmSaveAsync(DesignerPlan plan)
    {
        Confirmations++;
        return Task.FromResult(Confirms);
    }

    public Task ShowBlockedAsync(SaveBlocker blocker)
    {
        Blocked = blocker;
        return Task.CompletedTask;
    }

    public Task ShowRefusedAsync()
    {
        Refusals++;
        return Task.CompletedTask;
    }

    public Task ShowSaveWaitsAsync()
    {
        Waits++;
        return Task.CompletedTask;
    }

    public Task ShowSaveFailedAsync(CoreError failure, bool incomplete)
    {
        Failure = (failure.Code, incomplete);
        return Task.CompletedTask;
    }

    public Task<bool> ConfirmDiscardAsync() => Task.FromResult(true);

    public SaveBeforeClose RefreshAnswer { get; set; } = SaveBeforeClose.Cancel;

    // Whether each question before a Refresh offered Save.
    public List<bool> RefreshesAsked { get; } = [];

    public Task<SaveBeforeClose> AskSaveBeforeRefreshAsync(bool offerSave)
    {
        RefreshesAsked.Add(offerSave);
        return Task.FromResult(RefreshAnswer);
    }
}
