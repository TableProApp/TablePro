using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableTabEditingTests
{
    private readonly FakeSession _session = new() { TableRows = 3 };
    private readonly FakeTableView _view = new();
    private readonly FakeResults _results = new();
    private readonly TableTab _tab;

    public TableTabEditingTests()
    {
        _tab = new TableTab(
            _session,
            _view,
            _results,
            new TableName(null, "Artist"),
            ObjectKind.Table,
            () => new AppSettings());
        _view.Tab = _tab;
    }

    private FakeTableEditor Editor => _session.TableEditor;

    [Fact]
    public async Task APageReadMakesEditsForItsRowsAndAKeptEditStaysPending()
    {
        await _tab.RunAsync();

        var edits = Assert.IsType<TableEdits>(_tab.Edits);
        Assert.Equal(3, edits.DataRows);
        Assert.True(_tab.CanEdit);
        Assert.Null(_tab.StartEdit(1, 1, out var stored));
        Assert.Equal("r1c1", stored);
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
        Assert.True(_tab.HasUnsavedChanges);
        Assert.Null(_tab.StartEdit(1, 1, out var pending));
        Assert.Equal("Accept II", pending);
        Assert.Null(_tab.CommitEdit(1, 1, "r1c1"));
        Assert.False(_tab.HasUnsavedChanges);
        Assert.True(_view.EditsShown > 0);
    }

    [Fact]
    public async Task AStructureSaveHasThePendingRowEditsSavedOrDroppedFirst()
    {
        var designer = new FakeTableDesigner(new TableDraft(
            null,
            "Artist",
            [
                new DraftColumn("id", "id", "INTEGER", false, true, false, string.Empty, null, null, null),
                new DraftColumn("name", "name", "TEXT", true, false, false, string.Empty, null, null, null),
            ],
            [],
            [],
            null));
        _session.Designer = designer;
        await _tab.RunAsync();
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");

        _view.RowsAnswer = SaveBeforeClose.Cancel;
        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.Equal(0, designer.Runs);
        Assert.True(_tab.HasUnsavedChanges);

        _view.RowsAnswer = SaveBeforeClose.DontSave;
        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));
        Assert.Equal(2, _view.RowsAsked);
        Assert.Equal(1, designer.Runs);
        Assert.False(_tab.Edits!.HasChanges);
    }

    [Fact]
    public async Task SaveOnCloseSavesTheRowsThenTheStructureWithoutAskingAgain()
    {
        var designer = new FakeTableDesigner(new TableDraft(
            null,
            "Artist",
            [
                new DraftColumn("id", "id", "INTEGER", false, true, false, string.Empty, null, null, null),
                new DraftColumn("name", "name", "TEXT", true, false, false, string.Empty, null, null, null),
            ],
            [],
            [],
            null));
        _session.Designer = designer;
        await _tab.RunAsync();
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        _view.CloseAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () => new RowSaveOutcome.Saved(1);
        var saving = new Gate();
        Editor.Saving = saving;

        var closing = _tab.ConfirmCloseAsync(offerSave: true);
        await saving.Reached;
        saving.Open();
        var closed = await closing.WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);

        Assert.True(closed);
        Assert.Single(Editor.Saves);
        Assert.Equal(1, designer.Runs);
        Assert.Equal(0, _view.RowsAsked);
        Assert.Equal(2, _session.Queries.Count);
    }

    [Fact]
    public async Task ARefreshOfTheRowsReadsACleanDesignAgainAndLeavesADraftToDiscard()
    {
        var designer = new FakeTableDesigner(ArtistDraft());
        _session.Designer = designer;
        await _tab.RunAsync();
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));

        await _tab.RefreshAsync();
        await _tab.RefreshStaleDesignAsync();
        Assert.Equal(2, designer.Opens);
        Assert.False(design.IsStale);

        design.SetColumnName(design.Columns[1], "title");
        await _tab.RefreshAsync();
        await _tab.RefreshStaleDesignAsync();
        Assert.Equal(2, designer.Opens);
        Assert.Equal("title", design.Columns[1].Current.Name);

        await design.DiscardAsync();
        Assert.Equal(3, designer.Opens);
        Assert.Equal("name", design.Columns[1].Current.Name);
    }

    [Fact]
    public async Task NothingIsEditedWhileTheTabReadsItsRowsAfterAStructureSave()
    {
        var designer = new FakeTableDesigner(ArtistDraft());
        _session.Designer = designer;
        await _tab.RunAsync();
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        var reading = new Gate();
        _session.PageReading = reading;

        var saving = design.SaveAsync(TestContext.Current.CancellationToken);
        await reading.Reached;
        design.SetColumnName(design.Columns[1], "label");

        Assert.False(design.CanEdit);
        Assert.Equal("title", design.Columns[1].Current.Name);
        reading.Open();
        Assert.True(await saving);
        Assert.True(design.CanEdit);
    }

    [Fact]
    public async Task RowsSavedBeforeAStructureChangeAreReadAgainWhenItStops()
    {
        var designer = new FakeTableDesigner(ArtistDraft()) { Gate = SaveGate.Confirm };
        _session.Designer = designer;
        await _tab.RunAsync();
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView { Confirms = false }));
        design.SetColumnName(design.Columns[1], "title");
        _view.RowsAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () => new RowSaveOutcome.Saved(1);

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Single(Editor.Saves);
        Assert.Equal(0, designer.Runs);
        Assert.Equal(2, _session.Queries.Count);
    }

    [Fact]
    public async Task RowsSavedOnCloseAreReadAgainWhenTheStructureSaveFails()
    {
        var designer = new FakeTableDesigner(ArtistDraft())
        {
            Outcome = new TableSaveOutcome.Failed(new CoreError("driver.server", ["driver.server"], "driver.server", null, null)),
        };
        _session.Designer = designer;
        await _tab.RunAsync();
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        _view.CloseAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () => new RowSaveOutcome.Saved(1);

        Assert.False(await _tab.ConfirmCloseAsync(offerSave: true));

        Assert.Single(Editor.Saves);
        Assert.Equal(1, designer.Runs);
        Assert.Equal(2, _session.Queries.Count);
    }

    [Fact]
    public async Task TheRowsTakeNoEditWhileAStructureSaveRuns()
    {
        var running = new TaskCompletionSource<TableSaveOutcome>();
        var designer = new FakeTableDesigner(ArtistDraft()) { Running = running.Task };
        _session.Designer = designer;
        await _tab.RunAsync();
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");

        var saving = design.SaveAsync(TestContext.Current.CancellationToken);

        Assert.False(_tab.CanEdit);
        Assert.IsType<EditRefusal.Busy>(_tab.CommitEdit(1, 1, "Accept II"));
        running.SetResult(TableSaveOutcome.Done.Instance);
        Assert.True(await saving);
        Assert.True(_tab.CanEdit);
    }

    [Fact]
    public async Task AStructureSaveReadsTheRowsWithoutTheSortItsColumnsMayHaveMoved()
    {
        var designer = new FakeTableDesigner(ArtistDraft());
        _session.Designer = designer;
        await _tab.RunAsync();
        await _tab.SortAsync(new GridSort(1, SortDirection.Descending));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.NotNull(_session.Queries[^2].Sort);
        Assert.Null(_session.Queries[^1].Sort);
    }

    [Fact]
    public async Task AStructureSaveThatMayHaveLandedInPartReadsTheRowsAgain()
    {
        var designer = new FakeTableDesigner(ArtistDraft())
        {
            Outcome = new TableSaveOutcome.Unknown(new CoreError("driver.connection_lost", ["driver.connection_lost"], "lost", null, null)),
        };
        _session.Designer = designer;
        await _tab.RunAsync();
        var filter = new TableFilter(FilterCombinator.And, [new FilterRule("name", FilterOperator.IsNotNull, null)], null);
        await _tab.ApplyFilterAsync(filter);
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");

        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.True(design.SaveWaits);
        Assert.Equal(3, _session.Queries.Count);
        Assert.Same(filter, _tab.Filter);
        Assert.Equal(0, _view.FiltersFollowed);
    }

    [Fact]
    public async Task AFilterFollowsARenamedColumnAndDropsARuleOnADroppedOne()
    {
        var people = ArtistDraft() with
        {
            Columns =
            [
                .. ArtistDraft().Columns,
                new DraftColumn("note", "note", "TEXT", true, false, false, string.Empty, null, null, null),
            ],
        };
        var designer = new FakeTableDesigner(people);
        _session.Designer = designer;
        await _tab.RunAsync();
        await _tab.ApplyFilterAsync(new TableFilter(
            FilterCombinator.And,
            [
                new FilterRule("name", FilterOperator.IsNotNull, null),
                new FilterRule("note", FilterOperator.IsNull, null),
            ],
            null));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        design.RemoveColumn(design.Columns[2]);

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        var rule = Assert.Single(_tab.Filter!.Rules);
        Assert.Equal("title", rule.Column);
        Assert.Equal(1, _view.FiltersFollowed);
    }

    [Fact]
    public async Task DiscardAfterAnUnsureSaveHasTheRowsFollowWhatLanded()
    {
        var designer = new FakeTableDesigner(ArtistDraft())
        {
            Outcome = new TableSaveOutcome.Unknown(new CoreError("driver.connection_lost", ["driver.connection_lost"], "lost", null, null)),
        };
        _session.Designer = designer;
        await _tab.RunAsync();
        await _tab.ApplyFilterAsync(new TableFilter(FilterCombinator.And, [new FilterRule("name", FilterOperator.IsNotNull, null)], null));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));
        designer.Lands(design.Draft());

        await design.DiscardAsync();

        Assert.False(design.SaveWaits);
        Assert.Equal("title", Assert.Single(_tab.Filter!.Rules).Column);
        Assert.Equal(4, _session.Queries.Count);
    }

    [Fact]
    public async Task DiscardAfterAnUnsureRenameThatDidNotLandKeepsTheFilter()
    {
        var designer = new FakeTableDesigner(ArtistDraft())
        {
            Outcome = new TableSaveOutcome.Unknown(new CoreError("driver.connection_lost", ["driver.connection_lost"], "lost", null, null)),
        };
        _session.Designer = designer;
        await _tab.RunAsync();
        var filter = new TableFilter(FilterCombinator.And, [new FilterRule("name", FilterOperator.IsNotNull, null)], null);
        await _tab.ApplyFilterAsync(filter);
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        Assert.False(await design.SaveAsync(TestContext.Current.CancellationToken));

        await design.DiscardAsync();

        Assert.Same(filter, _tab.Filter);
    }

    [Fact]
    public async Task TheDraftHoldsWhileTheRowsAreSavedBeforeTheStructure()
    {
        var designer = new FakeTableDesigner(ArtistDraft());
        _session.Designer = designer;
        await _tab.RunAsync();
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        _view.RowsAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () => new RowSaveOutcome.Saved(1);
        var rows = new Gate();
        Editor.Saving = rows;

        var saving = design.SaveAsync(TestContext.Current.CancellationToken);
        await rows.Reached;
        design.SetColumnName(design.Columns[1], "label");
        var heldEdit = design.Columns[1].Current.Name;
        rows.Open();

        Assert.True(await saving);
        Assert.Equal("title", heldEdit);
        Assert.Equal(1, designer.Runs);
        Assert.True(design.CanEdit);
    }

    [Fact]
    public async Task AFilterFollowsALandedRenameEvenWhenANewColumnTakesTheOldName()
    {
        var designer = new FakeTableDesigner(ArtistDraft());
        _session.Designer = designer;
        await _tab.RunAsync();
        await _tab.ApplyFilterAsync(new TableFilter(FilterCombinator.And, [new FilterRule("name", FilterOperator.IsNotNull, null)], null));
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        var added = Assert.IsType<DesignColumn>(design.AddColumn());
        design.SetColumnName(added, "name");

        Assert.True(await design.SaveAsync(TestContext.Current.CancellationToken));

        Assert.Equal("title", Assert.Single(_tab.Filter!.Rules).Column);
    }

    private static TableDraft ArtistDraft() => new(
        null,
        "Artist",
        [
            new DraftColumn("id", "id", "INTEGER", false, true, false, string.Empty, null, null, null),
            new DraftColumn("name", "name", "TEXT", true, false, false, string.Empty, null, null, null),
        ],
        [],
        [],
        null);

    [Fact]
    public async Task TheDetailsShowEachColumnOfARowWithItsEditAndWhatMayBeEdited()
    {
        await _tab.RunAsync();
        Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));

        var fields = _tab.FieldsAt(1);

        Assert.Equal(["id", "name"], fields.Select(field => field.Name));
        Assert.Equal("TEXT", fields[1].TypeName);
        Assert.False(fields[0].CanEdit);
        Assert.Equal("Accept II", fields[1].Text);
        Assert.True(fields[1].IsEdited);
        Assert.True(fields[1].CanEdit);
        var stored = _tab.FieldsAt(2)[1];
        Assert.Equal("r2c1", stored.Text);
        Assert.False(stored.IsEdited);

        Assert.Null(_tab.SetValue(2, 1, CellValueKind.Null));
        Assert.True(_tab.FieldsAt(2)[1].IsNull);
        Assert.True(_tab.FieldsAt(2)[1].IsEdited);

        Assert.Null(_tab.AddRow(out var added));
        var newRow = _tab.FieldsAt(added);
        Assert.True(newRow[0].IsDefault);
        Assert.False(newRow[0].IsEdited);
        Assert.True(newRow[1].IsNull);
        Assert.True(newRow[1].CanEdit);
        Assert.Empty(_tab.FieldsAt(9));
    }

    [Fact]
    public async Task ABinaryCellTakesAFileOrNullAndNeverText()
    {
        Editor.Columns =
        [
            Editor.Columns[0] with { TakesBytes = true },
            Editor.Columns[1] with
            {
                Editable = false, EditableInNewRow = false, TakesEmpty = false, TakesDefault = true, TakesBytes = true,
            },
        ];
        Editor.Start = (_, _) => EditStart.Locked.Instance;
        await _tab.RunAsync();

        Assert.True(_tab.CanSetValue(1, 1, CellValueKind.Null));
        Assert.True(_tab.CanSetValue(1, 1, CellValueKind.Default));
        Assert.False(_tab.CanSetValue(1, 1, CellValueKind.Empty));
        Assert.False(_tab.CanSetValue(1, 0, CellValueKind.Null));
        Assert.False(_tab.CanSetBytes(1, 0));
        Assert.IsType<EditRefusal.CellLocked>(_tab.CommitEdit(1, 1, "0x01"));
        Assert.Null(_tab.SetValue(1, 1, CellValueKind.Null));
        Assert.Equal(CellEdit.Null.Instance, _tab.Edits!.GetCell(1, 1));

        Assert.Null(_tab.SetBytes(1, 1, new byte[100_000]));
        var field = _tab.FieldsAt(1, maxCharacters: 40)[1];
        Assert.Equal("0x" + new string('0', 40), field.Text);
        Assert.True(field is { TextCut: true, IsEdited: true, CanEdit: false });
        Assert.All(Editor.PendingBytesAsked, asked => Assert.True(asked <= 20 || asked == long.MaxValue));

        Editor.Columns = [Editor.Columns[0], Editor.Columns[1] with { Nullable = false }];
        Assert.False(_tab.CanSetValue(1, 1, CellValueKind.Null));
        _tab.DeleteRows([1]);
        Assert.False(_tab.CanSetBytes(1, 1));
    }

    [Fact]
    public async Task ACopyOfALoadedFileTakesAllOfItOrNothing()
    {
        Editor.Columns = [Editor.Columns[0], Editor.Columns[1] with { Editable = false, TakesBytes = true }];
        Editor.Start = (_, _) => EditStart.Locked.Instance;
        await _tab.RunAsync();
        var file = Enumerable.Range(0, 70_000).Select(index => (byte)index).ToArray();
        _tab.SetBytes(1, 1, file);
        _tab.AddRow(out var added);
        _tab.SetBytes(added, 1, file);
        _tab.SetBytes(2, 1, new byte[64]);

        var taken = _tab.Edits!.Snapshot();
        Assert.True(taken.TryGetCell(1, 1, out var cell));
        Assert.True(taken.TryGetCell(2, 1, out var whole));

        Assert.Equal("0x" + Convert.ToHexStringLower(file.AsSpan(0, 64)), cell.Text);
        Assert.Equal("0x" + Convert.ToHexStringLower(file), cell.ReadWhole!());
        Assert.Equal("0x" + Convert.ToHexStringLower(file), taken.GetAddedCell(0, 1).ReadWhole!());
        Assert.Null(whole.ReadWhole);

        Editor.PendingBytesAsked.Clear();
        Assert.IsType<EditRefusal.CellLocked>(_tab.StartEdit(1, 1, out _));
        Assert.Empty(Editor.PendingBytesAsked);

        // A change elsewhere, and one the core refuses, leave the copy to go on.
        _tab.SetBytes(2, 1, new byte[] { 1 });
        _tab.AddRow(out _);
        _tab.DeleteRows([0]);
        Editor.Checker = (_, _, _) => new CoreError("edit.bytes_too_long", ["edit.bytes_too_long"], "too long", null, null);
        Assert.NotNull(_tab.SetBytes(1, 1, file));
        Editor.Checker = (_, _, _) => null;
        Assert.Equal(2 + (2 * file.Length), cell.ReadWhole!().Length);

        // Another file of the same start and length is not the one the copy took.
        file[^1]++;
        _tab.SetBytes(1, 1, file);
        Assert.Throws<PendingValueChangedException>(() => cell.ReadWhole!());

        // A save that lands drops its rows before the tab hears of it.
        var draft = _tab.Edits.Snapshot().GetAddedCell(0, 1);
        Editor.Discard();
        Assert.Throws<PendingValueChangedException>(() => draft.ReadWhole!());
    }

    [Fact]
    public async Task TheTablesInfoIsReadOnceAndAgainAfterARefresh()
    {
        _session.Info = new TableInfo(new RowEstimate(3, IsExact: true), "Artists", 8192, 4096, 12288);
        await _tab.RunAsync();

        var info = await _tab.LoadInfoAsync(refresh: false);
        await _tab.LoadInfoAsync(refresh: false);
        Assert.Equal(1, _session.InfoReads);
        Assert.Equal("Artists", info?.Comment);

        await _tab.RefreshAsync();
        await _tab.LoadInfoAsync(refresh: false);
        Assert.Equal(2, _session.InfoReads);

        _session.InfoFailure = Errors.Of("ffi.unexpected");
        Assert.Null(await _tab.LoadInfoAsync(refresh: true));
        Assert.Single(_view.InfoFailures);
    }

    [Fact]
    public void TheServerIsTheOneTheConnectionReachesNow()
    {
        var upgraded = new ServerIdentity("PostgreSQL", "17.2", "17.2 (Debian 17.2-1.pgdg120+1)", ServerKind.Server);

        var before = _tab.Server;
        _session.Server = upgraded;

        Assert.NotNull(before);
        Assert.Equal(ServerKind.Library, before.Kind);
        Assert.Same(upgraded, _tab.Server);
    }

    [Fact]
    public async Task AnEditTheCoreRefusesIsNotKeptAndSaysWhy()
    {
        var failure = Errors.Of("edit.invalid_integer");
        Editor.Checker = (_, _, _) => failure;
        await _tab.RunAsync();

        var refusal = Assert.IsType<EditRefusal.Invalid>(_tab.CommitEdit(0, 1, "x"));

        Assert.Same(failure, refusal.Failure);
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task AValueWithNoTextToEditARowMarkedForDeleteAndACellPastThePageDoNotOpen()
    {
        Editor.Start = (_, column) =>
            column == 1 ? (EditStart)EditStart.Locked.Instance : new EditStart.Editable("1", IsNull: false);
        await _tab.RunAsync();

        Assert.IsType<EditRefusal.CellLocked>(_tab.StartEdit(0, 1, out _));
        Assert.Null(_tab.DeleteRows([2]));
        Assert.IsType<EditRefusal.RowDeleted>(_tab.StartEdit(2, 0, out _));
        Assert.IsType<EditRefusal.CellLocked>(_tab.StartEdit(9, 0, out _));
        Assert.IsType<EditRefusal.CellLocked>(_tab.CommitEdit(0, 1, "x"));
    }

    [Fact]
    public async Task AReadOnlyConnectionLocksEveryEditAndSaysWhy()
    {
        Editor.Lock = EditLock.ReadOnlyConnection;
        await _tab.RunAsync();

        Assert.True(_tab.AcceptsEdits);
        Assert.False(_tab.CanEdit);
        Assert.Equal(new EditRefusal.TableLocked(EditLock.ReadOnlyConnection), _tab.StartEdit(0, 1, out _));
        Assert.IsType<EditRefusal.TableLocked>(_tab.AddRow(out _));
        Assert.IsType<EditRefusal.TableLocked>(_tab.DeleteRows([0]));
        Assert.False(_tab.CanSetValue(0, 1, CellValueKind.Null));
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ATableEditorThatCannotOpenLeavesThePageShownAndReadOnly()
    {
        _session.TableEditorFailure = Errors.Of("catalog.columns_unavailable");

        await _tab.RunAsync();

        Assert.Single(_session.Queries);
        Assert.Null(_tab.Edits);
        Assert.False(_tab.AcceptsEdits);
        Assert.IsType<EditRefusal.Busy>(_tab.StartEdit(0, 1, out _));
    }

    [Fact]
    public async Task TheTableEditorOpensWithThePageAndAgainOnRefresh()
    {
        await _tab.RunAsync();
        await _tab.FirstPageAsync();

        Assert.Equal(1, _session.TableEditorOpens);

        await _tab.RefreshAsync();

        Assert.Equal(2, _session.TableEditorOpens);
        Assert.Equal<bool>([false, true], _session.TableEditorRefreshes);
    }

    [Fact]
    public async Task SetValueOffersWhatTheColumnTakesAndDefaultInANewRowWhereTheServerFillsIt()
    {
        Editor.Columns =
        [
            Editor.Columns[0],
            Editor.Columns[1],
            new(
                "Country",
                Editable: true,
                EditableInNewRow: true,
                CellEdit.ServerDefault.Instance,
                Nullable: false,
                PrimaryKey: false,
                TakesEmpty: false,
                TakesDefault: true),
        ];
        await _tab.RunAsync();
        var edits = Assert.IsType<TableEdits>(_tab.Edits);

        Assert.False(_tab.CanSetValue(0, 0, CellValueKind.Null));
        Assert.True(_tab.CanSetValue(0, 1, CellValueKind.Null));
        Assert.True(_tab.CanSetValue(0, 1, CellValueKind.Empty));
        Assert.False(_tab.CanSetValue(0, 2, CellValueKind.Empty));
        Assert.False(_tab.CanSetValue(0, 1, CellValueKind.Default));
        Assert.True(_tab.CanSetValue(0, 2, CellValueKind.Default));
        Assert.Null(_tab.AddRow(out var row));
        Assert.False(_tab.CanSetValue(row, 0, CellValueKind.Default));
        Assert.False(_tab.CanSetValue(row, 1, CellValueKind.Default));
        Assert.True(_tab.CanSetValue(row, 2, CellValueKind.Default));
        Assert.Null(_tab.SetValue(0, 1, CellValueKind.Null));
        Assert.Null(_tab.SetValue(1, 1, CellValueKind.Empty));
        Assert.Null(_tab.SetValue(2, 2, CellValueKind.Default));
        Assert.IsType<EditRefusal.CellLocked>(_tab.SetValue(0, 0, CellValueKind.Null));

        Assert.Equal(CellEdit.Null.Instance, edits.GetCell(0, 1));
        Assert.Equal(new CellEdit.Text(string.Empty), edits.GetCell(1, 1));
        Assert.Equal(CellEdit.ServerDefault.Instance, edits.GetCell(2, 2));
    }

    [Fact]
    public async Task APageWhoseKeysCannotBeReadBackExactlyIsReadOnly()
    {
        Editor.PageLock = EditLock.KeyUnreadable;

        await _tab.RunAsync();

        Assert.Equal(EditLock.KeyUnreadable, _tab.Lock);
        Assert.False(_tab.CanEdit);
        Assert.Equal(new EditRefusal.TableLocked(EditLock.KeyUnreadable), _tab.StartEdit(0, 1, out _));
    }

    [Fact]
    public async Task AnOpenEditTheGridCannotKeepHoldsBackAReloadAndAClose()
    {
        await _tab.RunAsync();
        _view.CommitsOpenEdit = false;

        await _tab.RefreshAsync();

        Assert.Single(_session.Queries);
        Assert.False(await _tab.ConfirmCloseAsync(offerSave: true));
        Assert.Equal(0, _view.ClosesAsked);
    }

    [Fact]
    public async Task AddDuplicateDeleteAndRestoreChangeThePendingRows()
    {
        await _tab.RunAsync();
        var edits = Assert.IsType<TableEdits>(_tab.Edits);

        Assert.Null(_tab.AddRow(out var added));
        Assert.Equal(3, added);
        Assert.Equal(1, _tab.FirstColumnToFill);
        Assert.Null(_tab.DuplicateRows([1, 0], out var last));
        Assert.Equal(5, last);
        Assert.Equal(new CellEdit.Text("r0c1"), edits.GetCell(4, 1));
        Assert.Equal(CellEdit.ServerDefault.Instance, edits.GetCell(4, 0));
        Assert.Null(_tab.DeleteRows([0, added]));
        Assert.True(edits.IsDeleted(0));
        Assert.Equal(2, edits.AddedRows);
        Assert.Null(_tab.RestoreRows([0]));
        Assert.False(edits.IsDeleted(0));
    }

    [Fact]
    public async Task ARowPastTheFirstWhoseKeyCannotBeReadIsRefusedWithTheRowsPickedWithIt()
    {
        var unreadable = new CoreError("edit.key_unreadable", ["edit.key_unreadable"], "unreadable", null, null);
        Editor.KeyFailure = row => row == 2 ? unreadable : null;
        await _tab.RunAsync();
        var edits = Assert.IsType<TableEdits>(_tab.Edits);

        var duplicate = _tab.DuplicateRows([0, 2], out var last);
        var delete = _tab.DeleteRows([0, 2]);

        Assert.Null(_tab.Lock);
        Assert.Equal("edit.key_unreadable", Assert.IsType<EditRefusal.Invalid>(duplicate).Failure.Code);
        Assert.Equal("edit.key_unreadable", Assert.IsType<EditRefusal.Invalid>(delete).Failure.Code);
        Assert.Equal(-1, last);
        Assert.Equal(0, edits.AddedRows);
        Assert.False(edits.IsDeleted(0));
        Assert.Null(_tab.DeleteRows([0]));
        Assert.True(edits.IsDeleted(0));
    }

    [Fact]
    public async Task ARowHoldingAValueNoCopyNamesExactlyIsNotDuplicated()
    {
        Editor.Copies = row => row != 1;
        await _tab.RunAsync();

        Assert.Equal(EditRefusal.NotCopyable.Instance, _tab.DuplicateRows([0, 1], out var none));
        Assert.Null(_tab.DuplicateRows([0], out var last));

        Assert.Equal(-1, none);
        Assert.Equal(3, last);
        Assert.Equal(1, Assert.IsType<TableEdits>(_tab.Edits).AddedRows);
    }

    [Fact]
    public async Task EveryReloadAsksWhileChangesArePendingAndANoKeepsThem()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.ReloadAnswer = SaveBeforeClose.Cancel;

        await _tab.RefreshAsync();
        await _tab.SortAsync(new GridSort(1, SortDirection.Ascending));
        await _tab.ResizeAsync(500);
        await _tab.FirstPageAsync();

        Assert.Equal<ReloadReason>(
            [ReloadReason.Refresh, ReloadReason.Sort, ReloadReason.PageSize, ReloadReason.Page],
            _view.ReloadsAsked);
        Assert.Single(_session.Queries);
        Assert.True(_tab.HasUnsavedChanges);
        Assert.False(await _tab.MayReloadAsync(ReloadReason.Refresh));

        _view.ReloadAnswer = SaveBeforeClose.DontSave;
        await _tab.RefreshAsync();

        Assert.Equal(2, _session.Queries.Count);
        Assert.False(_tab.HasUnsavedChanges);
        Assert.NotNull(_tab.Edits);
    }

    [Fact]
    public async Task ARestoreDropsTheRowsTheOpenEditAndTheStructureWithoutAskingOrSaving()
    {
        _session.Designer = new FakeTableDesigner(ArtistDraft());
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.HasOpenEdit = true;
        _view.CommitsOpenEdit = false;
        var design = Assert.IsType<TableDesign>(await _tab.OpenDesignAsync(new FakeDesignView()));
        design.SetColumnName(design.Columns[1], "title");
        Assert.True(_tab.HasDatabaseChanges);

        await _tab.DropDatabaseChangesAsync();
        _view.CommitsOpenEdit = true;
        await _tab.RefreshAsync();

        Assert.False(_tab.HasDatabaseChanges);
        Assert.Equal("name", design.Columns[1].Current.Name);
        Assert.Empty(_view.ReloadsAsked);
        Assert.Empty(Editor.Saves);
        Assert.Equal(2, _session.Queries.Count);
    }

    [Fact]
    public async Task SaveBeforeAReloadWritesEveryChangeThenGoesOn()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.ReloadAnswer = SaveBeforeClose.Save;
        var saving = new Gate();
        Editor.Saving = saving;

        var sorting = _tab.SortAsync(new GridSort(1, SortDirection.Descending));
        await saving.Reached;

        // Nothing is read while the save still runs.
        Assert.Single(_session.Queries);
        saving.Open();
        await sorting.WaitAsync(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken);

        Assert.Single(Editor.Saves);
        Assert.Equal<ReloadReason>([ReloadReason.Sort], _view.ReloadsAsked);
        Assert.Equal<bool>([true], _view.ReloadsOfferSave);
        Assert.Equal(new ColumnSort(1, false), _session.Queries[^1].Sort);
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ASaveBeforeAReloadThatDoesNotLandHoldsTheReloadBackAndKeepsTheChanges()
    {
        await _tab.RunAsync();
        _tab.DeleteRows([1]);
        _view.ReloadAnswer = SaveBeforeClose.Save;
        Editor.Verdict = SaveGate.Confirm;

        // Cancel at the delete question, then at Safe Mode's, then a save the server rolled back.
        _view.ConfirmsDelete = false;
        await _tab.RefreshAsync();
        _view.ConfirmsDelete = true;
        _view.ConfirmsSave = false;
        await _tab.SortAsync(new GridSort(1, SortDirection.Ascending));
        Assert.Empty(Editor.Saves);
        _view.ConfirmsSave = true;
        Editor.Outcome = () => new RowSaveOutcome.RolledBack(Errors.Of("driver.row_guard_failed"), 1);
        await _tab.ResizeAsync(500);
        await _tab.ApplyFilterAsync(new TableFilter(
            FilterCombinator.And, [new FilterRule("Name", FilterOperator.Contains, new FilterValue.One("AC"))], null));

        Assert.Equal(2, Editor.Saves.Count);
        Assert.Equal(4, _view.ReloadsAsked.Count);
        Assert.Single(_session.Queries);
        Assert.Equal(GridSort.None, _results.Sort);
        Assert.Equal(1_000, _tab.Page.Size);
        Assert.Null(_tab.Filter);
        Assert.True(_tab.IsDeleted(1));
    }

    [Fact]
    public async Task ASaveThatMayHaveLandedHoldsTheReloadBackAndIsNotOfferedAgain()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.ReloadAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () => new RowSaveOutcome.Unknown(Errors.Of("driver.commit_outcome_unknown"), 0);

        await _tab.RefreshAsync();
        _view.ReloadAnswer = SaveBeforeClose.Cancel;
        await _tab.RefreshAsync();

        Assert.Equal<bool>([true, false], _view.ReloadsOfferSave);
        Assert.Single(Editor.Saves);
        Assert.Single(_session.Queries);
        Assert.True(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task AMoveWorkedOutFromTheTotalCountsTheRowsTheSaveLeft()
    {
        _session.TableRows = 5;
        await _tab.RunAsync();
        await _tab.ResizeAsync(2);
        // An estimate this large holds the count after the save back, so only the move itself can ask for it.
        _session.Estimate = new RowEstimate(2_000_000, IsExact: false);
        _view.ReloadAnswer = SaveBeforeClose.Save;
        var left = 7;
        Editor.Outcome = () =>
        {
            _session.TableRows = left;
            return new RowSaveOutcome.Saved(1);
        };

        _tab.CommitEdit(0, 1, "changed");
        await _tab.LastPageAsync();
        Assert.Equal(6, _tab.Page.Offset);

        await _tab.FirstPageAsync();
        left = 3;
        _tab.CommitEdit(0, 1, "again");
        await _tab.GoToPageAsync(4);
        Assert.Equal(2, _tab.Page.Offset);

        await _tab.FirstPageAsync();
        left = 9;
        _tab.CommitEdit(0, 1, "once more");
        await _tab.ShowAllRowsAsync();
        Assert.Equal(9, _tab.Page.Size);
        Assert.Equal(9, _tab.Page.Rows);
        Assert.Equal(3, Editor.Saves.Count);
    }

    [Fact]
    public async Task NextPageStaysWhereTheSaveLeftNoPageAfterThisOne()
    {
        _session.TableRows = 3;
        await _tab.RunAsync();
        await _tab.ResizeAsync(2);
        Assert.True(_tab.Page.HasNext);
        _view.ReloadAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () =>
        {
            _session.TableRows = 1;
            return new RowSaveOutcome.Saved(2);
        };

        _tab.DeleteRows([0, 1]);
        await _tab.NextPageAsync();

        Assert.Single(Editor.Saves);
        Assert.Equal(0, _tab.Page.Offset);
        Assert.Equal(1, _tab.Page.Rows);
    }

    [Fact]
    public async Task ANewPageSizeAfterASaveDropsTheTotalFromBeforeIt()
    {
        _session.TableRows = 5;
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.ReloadAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () =>
        {
            _session.TableRows = 7;
            return new RowSaveOutcome.Saved(1);
        };

        await _tab.ResizeAsync(2);

        Assert.Equal(2, _tab.Page.Size);
        Assert.Equal(7, _tab.Page.Total);
    }

    [Fact]
    public async Task DiscardAsksFirstAndForgetsEveryChange()
    {
        await _tab.RunAsync();
        _tab.AddRow(out _);
        _view.Discards = false;

        await _tab.DiscardAsync();

        Assert.True(_tab.HasUnsavedChanges);
        Assert.Equal(0, _view.OpenEditsDiscarded);

        _view.Discards = true;
        await _tab.DiscardAsync();

        Assert.False(_tab.HasUnsavedChanges);
        Assert.Equal(1, _view.OpenEditsDiscarded);
        Assert.Single(_session.Queries);
    }

    [Fact]
    public async Task AValueHoldingANulIsShownInTheDetailsButNotEditedThere()
    {
        Editor.Start = (_, column) => new EditStart.Editable(column == 1 ? "before\0after" : "1", IsNull: false);
        await _tab.RunAsync();

        var field = _tab.FieldsAt(0)[1];

        Assert.Equal("before\0after", field.Text);
        Assert.False(field.CanEdit);

        // A pending copy of such a value, as Duplicate makes, is read only there too.
        Assert.Null(_tab.CommitEdit(1, 1, "copied\0value"));
        Assert.False(_tab.FieldsAt(1)[1].CanEdit);
        Assert.Null(_tab.CommitEdit(2, 1, "plain"));
        Assert.True(_tab.FieldsAt(2)[1].CanEdit);

        // Past the pane's bound a pending value shows its start, read only, as a stored one does.
        var cut = _tab.FieldsAt(2, maxCharacters: 3)[1];
        Assert.Equal("pla", cut.Text);
        Assert.True(cut.TextCut);
        Assert.False(cut.CanEdit);
    }

    [Fact]
    public async Task PreviewShowsThePlannedStatementsOrWhyThereAreNone()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _tab.DeleteRows([1]);
        _tab.AddRow(out _);

        await _tab.PreviewAsync();

        var (statements, failure) = Assert.Single(_view.Previews);
        Assert.Null(failure);
        Assert.Equal<string>(["UPDATE", "DELETE", "INSERT"], statements.Select(statement => statement.Sql));

        Editor.PlanFailure = Errors.Of("build.no_insert_values");
        await _tab.PreviewAsync();

        Assert.Equal("build.no_insert_values", _view.Previews[^1].Failure?.Code);
        Assert.DoesNotContain(Editor.Saves, save => save.Runs > 0);
        Assert.True(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ASaveThatWritesClearsTheChangesAndReadsThePageAgainWithoutAsking()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        Assert.True(await _tab.SaveAsync());

        Assert.False(_tab.HasUnsavedChanges);
        Assert.Equal(2, _session.Queries.Count);
        Assert.Empty(_view.ReloadsAsked);
        Assert.Empty(_view.DeletesAsked);
        Assert.Empty(_view.SavesAsked);
        var save = Assert.Single(Editor.Saves);
        Assert.Equal(1, save.Runs);
        Assert.True(save.Confirmed);
        Assert.Equal<string>(["saving", "saved"], _view.Shown);
        Assert.False(_tab.IsSaving);
    }

    [Fact]
    public async Task EveryDeleteIsAskedAboutAndANoSavesNothing()
    {
        await _tab.RunAsync();
        _tab.DeleteRows([0, 2]);
        _view.ConfirmsDelete = false;

        Assert.False(await _tab.SaveAsync());

        Assert.Equal(("Artist", 2), Assert.Single(_view.DeletesAsked));
        Assert.Empty(Editor.Saves);
        Assert.True(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ConfirmWritesShowsTheStatementsAfterTheDeleteQuestionAndCancelSavesNothing()
    {
        Editor.Verdict = SaveGate.Confirm;
        await _tab.RunAsync();
        _tab.DeleteRows([1]);
        _view.ConfirmsSave = false;

        Assert.False(await _tab.SaveAsync());

        Assert.Single(_view.DeletesAsked);
        Assert.Equal("DELETE", Assert.Single(Assert.Single(_view.SavesAsked)).Sql);
        Assert.Equal(1, _view.SavesCancelled);
        Assert.Empty(Editor.Saves);

        _view.ConfirmsSave = true;

        Assert.True(await _tab.SaveAsync());
        Assert.Equal(1, Editor.Saves[^1].Runs);
        Assert.True(Editor.Saves[^1].Confirmed);
    }

    [Fact]
    public async Task AReadOnlyLevelAtSaveTimeRefusesTheSave()
    {
        Editor.Verdict = SaveGate.Refuse;
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        Assert.False(await _tab.SaveAsync());

        Assert.Equal(new EditRefusal.TableLocked(EditLock.ReadOnlyConnection), Assert.Single(_view.Refusals));
        Assert.Empty(Editor.Saves);
        Assert.True(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task APlanWithNothingToWriteDropsTheChanges()
    {
        Editor.PlansNothing = true;
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "1.0");

        Assert.True(await _tab.SaveAsync());

        Assert.False(_tab.HasUnsavedChanges);
        Assert.Empty(Editor.Saves);
        Assert.Single(_session.Queries);
    }

    [Fact]
    public async Task ARolledBackSaveKeepsEveryChangeAndShowsTheRowItStoppedAt()
    {
        Editor.Outcome = () => new RowSaveOutcome.RolledBack(Errors.Of("driver.row_guard_failed"), 2);
        await _tab.RunAsync();
        _tab.DeleteRows([0]);
        _tab.CommitEdit(2, 1, "changed");

        Assert.False(await _tab.SaveAsync());

        var (failure, incomplete) = Assert.Single(_view.Failures);
        Assert.Equal("driver.row_guard_failed", failure.Code);
        Assert.False(incomplete);
        Assert.Equal(2, Assert.Single(_view.Focused));
        Assert.True(_tab.HasUnsavedChanges);
        Assert.True(_tab.CanSave);
        Assert.Single(_session.Queries);
    }

    [Fact]
    public async Task AnUnknownOutcomeKeepsTheChangesAndRefusesASaveUntilTheRowsAreReadAgain()
    {
        Editor.Outcome = () => new RowSaveOutcome.Unknown(Errors.Of("driver.commit_outcome_unknown"), 0);
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        Assert.False(await _tab.SaveAsync());

        Assert.True(Assert.Single(_view.Failures).Incomplete);
        Assert.Equal(0, Assert.Single(_view.Focused));
        Assert.True(_tab.HasUnsavedChanges);
        Assert.False(_tab.CanSave);
        Assert.False(await _tab.SaveAsync());
        Assert.IsType<EditRefusal.SaveBlocked>(Assert.Single(_view.Refusals));
        Assert.Single(Editor.Saves);

        await _tab.RefreshAsync();
        _tab.CommitEdit(0, 1, "again");

        Assert.True(_tab.CanSave);
    }

    [Fact]
    public async Task ASaveTheCoreRefusesToRunKeepsTheChanges()
    {
        Editor.Outcome = () => throw new TableProException(Errors.Of("edit.safe_mode_changed"));
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        Assert.False(await _tab.SaveAsync());

        Assert.Equal("edit.safe_mode_changed", Assert.Single(_view.Failures).Failure.Code);
        Assert.False(Assert.Single(_view.Failures).Incomplete);
        Assert.True(_tab.HasUnsavedChanges);
        Assert.True(_tab.CanSave);
        Assert.False(_tab.IsSaving);
    }

    [Fact]
    public async Task AnyOtherFailureOfARunningSaveIsTakenAsMaybeWrittenAndBlocksTheNext()
    {
        Editor.Outcome = () => throw new TableProException(Errors.Of("ffi.panicked"));
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        Assert.False(await _tab.SaveAsync());

        Assert.True(Assert.Single(_view.Failures).Incomplete);
        Assert.True(_tab.HasUnsavedChanges);
        Assert.False(_tab.CanSave);
    }

    [Fact]
    public async Task ADiscardingReloadClearsTheSaveBlockEvenWhenTheReloadFails()
    {
        Editor.Outcome = () => new RowSaveOutcome.Unknown(Errors.Of("driver.commit_outcome_unknown"), null);
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        Assert.False(await _tab.SaveAsync());
        _session.QueryFailure = Errors.Of("ffi.not_connected");

        await _tab.RefreshAsync();
        _tab.CommitEdit(0, 1, "again");

        Assert.Equal("error ffi.not_connected", _results.Shown[^1]);
        Assert.True(_tab.CanSave);
    }

    [Fact]
    public async Task AValueStillInTheOpenEditorCountsAsUnsavedAndSaveKeepsItFirst()
    {
        await _tab.RunAsync();
        _view.HasOpenEdit = true;
        _view.OnCommit = () => _tab.CommitEdit(0, 1, "typed");

        Assert.True(_tab.HasUnsavedChanges);
        Assert.True(_tab.CanSave);
        Assert.True(await _tab.SaveAsync());

        Assert.False(_view.HasOpenEdit);
        Assert.Equal(1, Assert.Single(Editor.Saves).Runs);
        Assert.Equal("UPDATE", Assert.Single(Assert.Single(Editor.Previews).Statements).Sql);
    }

    [Fact]
    public async Task AnOpenEditorWhoseTextIsUnchangedClosesWithoutAQuestion()
    {
        await _tab.RunAsync();
        _view.HasOpenEdit = true;

        Assert.True(_tab.HasUnsavedChanges);
        Assert.True(await _tab.ConfirmCloseAsync(offerSave: true));

        Assert.Equal(0, _view.ClosesAsked);
    }

    [Fact]
    public async Task ACloseWhileASaveRunsWaitsForItAndAsksNothingOnceItSaved()
    {
        var saving = new Gate();
        Editor.Saving = saving;
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        var save = _tab.SaveAsync();
        await saving.Reached;
        var closing = _tab.ConfirmCloseAsync(offerSave: true);
        var waited = !closing.IsCompleted;
        saving.Open();

        Assert.True(await closing);
        Assert.True(await save);
        Assert.True(waited);
        Assert.Equal(0, _view.ClosesAsked);
    }

    [Fact]
    public async Task MakingTheConnectionReadOnlyOffersOnlyDontSaveAndCancel()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.CloseAnswer = SaveBeforeClose.Save;

        Assert.False(await _tab.ConfirmCloseAsync(offerSave: false));

        Assert.False(_view.OffersSave);
        Assert.Empty(Editor.Saves);

        _view.CloseAnswer = SaveBeforeClose.DontSave;

        Assert.True(await _tab.ConfirmCloseAsync(offerSave: false));
    }

    [Fact]
    public async Task AnOpenEditTheGridCannotKeepStopsTheSave()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.CommitsOpenEdit = false;

        Assert.False(await _tab.SaveAsync());

        Assert.Empty(Editor.Saves);
    }

    [Fact]
    public async Task ClosingDuringASaveWaitsForItAndReadsNothingAfter()
    {
        var saving = new Gate();
        Editor.Saving = saving;
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");

        var save = _tab.SaveAsync();
        await saving.Reached;
        var closing = _tab.CloseAsync();
        var waited = !closing.IsCompleted;
        saving.Open();

        Assert.True(await save);
        await closing;
        Assert.True(waited);
        Assert.Single(_session.Queries);
        Assert.Equal(1, Editor.Disposals);
        Assert.Equal(1, _session.Releases);
    }

    [Fact]
    public async Task ACloseAsksAboutPendingChangesAndClosesOnlyOnceTheyAreSavedOrLeft()
    {
        await _tab.RunAsync();

        Assert.True(await _tab.ConfirmCloseAsync(offerSave: true));
        Assert.Equal(0, _view.ClosesAsked);

        _tab.CommitEdit(0, 1, "changed");
        _view.CloseAnswer = SaveBeforeClose.Cancel;
        Assert.False(await _tab.ConfirmCloseAsync(offerSave: true));
        _view.CloseAnswer = SaveBeforeClose.DontSave;
        Assert.True(await _tab.ConfirmCloseAsync(offerSave: true));
        Assert.True(_tab.HasUnsavedChanges);

        _view.CloseAnswer = SaveBeforeClose.Save;
        Editor.Outcome = () => new RowSaveOutcome.RolledBack(Errors.Of("driver.rolled_back"), null);
        Assert.False(await _tab.ConfirmCloseAsync(offerSave: true));
        Editor.Outcome = () => new RowSaveOutcome.Saved(1);
        Assert.True(await _tab.ConfirmCloseAsync(offerSave: true));

        Assert.False(_tab.HasUnsavedChanges);
        Assert.Equal(4, _view.ClosesAsked);
        Assert.Single(_session.Queries);
    }
}
