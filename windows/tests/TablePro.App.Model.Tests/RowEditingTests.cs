using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The edits and saves a table tab's page and a query tab's result share, each case run over both.
public sealed class RowEditingTests
{
    public static TheoryData<bool> Tabs => [false, true];

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task AReadOnlyLevelAtSaveTimeRefusesTheSaveAndKeepsTheChanges(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        tab.Editor.Verdict = SaveGate.Refuse;
        Assert.Null(tab.CommitEdit("changed"));

        Assert.False(await tab.SaveAsync());

        Assert.Equal(new EditRefusal.TableLocked(EditLock.ReadOnlyConnection), Assert.Single(tab.Refusals));
        Assert.Empty(tab.Editor.Saves);
        Assert.True(tab.HasUnsavedChanges);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task ANoToTheDeleteQuestionSavesNothingAndAsksNothingMore(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        tab.Editor.Verdict = SaveGate.Confirm;
        Assert.Null(tab.DeleteRow(1));
        tab.ConfirmsDelete = false;

        Assert.False(await tab.SaveAsync());

        Assert.Equal(0, tab.SavesAsked);
        Assert.Empty(tab.Editor.Saves);
        Assert.True(tab.HasUnsavedChanges);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task ATabThatClosesWhileItsDeleteQuestionIsUpSavesNothing(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        Assert.Null(tab.DeleteRow(1));
        tab.OnDeleteAsked(() => _ = tab.Tab.CloseAsync());

        Assert.False(await tab.SaveAsync());

        Assert.Empty(tab.Editor.Saves);
        Assert.Empty(tab.Failures);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task APlanWithNothingToWriteDropsTheChangesAndCountsAsSaved(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        tab.Editor.PlansNothing = true;
        Assert.Null(tab.CommitEdit("1.0"));

        Assert.True(await tab.SaveAsync());

        Assert.False(tab.HasUnsavedChanges);
        Assert.Empty(tab.Editor.Saves);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task ARolledBackSaveKeepsTheChangesForAnotherTryAndShowsItsRow(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        tab.Editor.Outcome = () => new RowSaveOutcome.RolledBack(Errors.Of("driver.row_guard_failed"), 2);
        Assert.Null(tab.CommitEdit("changed"));

        Assert.False(await tab.SaveAsync());

        Assert.False(Assert.Single(tab.Failures).Incomplete);
        Assert.Equal(2, Assert.Single(tab.Focused));
        Assert.True(tab.CanSave);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task ASaveTheCoreRefusesBeforeItSendsAnythingDoesNotBlockTheNext(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        tab.Editor.Outcome = () => throw new TableProException(Errors.Of("edit.safe_mode_changed"));
        Assert.Null(tab.CommitEdit("changed"));

        Assert.False(await tab.SaveAsync());

        Assert.False(Assert.Single(tab.Failures).Incomplete);
        Assert.True(tab.CanSave);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task AFailureThatMayHaveWrittenBlocksTheNextSave(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        tab.Editor.Outcome = () => throw new TableProException(Errors.Of("ffi.panicked"));
        Assert.Null(tab.CommitEdit("changed"));
        Assert.False(await tab.SaveAsync());

        Assert.False(await tab.SaveAsync());

        Assert.True(Assert.Single(tab.Failures).Incomplete);
        Assert.IsType<EditRefusal.SaveBlocked>(Assert.Single(tab.Refusals));
        Assert.Single(tab.Editor.Saves);
        Assert.False(tab.CanSave);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task AnOpenEditTheGridCannotKeepStopsASaveAndAPreview(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        Assert.Null(tab.CommitEdit("changed"));
        tab.CommitsOpenEdit = false;

        Assert.False(await tab.SaveAsync());
        await tab.PreviewAsync();

        Assert.Empty(tab.Editor.Saves);
        Assert.Empty(tab.Editor.Previews);
    }

    [Theory]
    [MemberData(nameof(Tabs))]
    public async Task NothingIsEditedWhileASaveRunsAndACloseWaitsForIt(bool result)
    {
        var tab = await EditedTab.OpenAsync(result);
        var saving = new Gate();
        tab.Editor.Saving = saving;
        Assert.Null(tab.CommitEdit("changed"));

        var save = tab.SaveAsync();
        await saving.Reached;
        var refused = tab.CommitEdit("again");
        var closing = tab.Tab.ConfirmCloseAsync(offerSave: true);
        var waited = !closing.IsCompleted;
        saving.Open();

        Assert.True(await save);
        Assert.True(await closing);
        Assert.IsType<EditRefusal.Busy>(refused);
        Assert.True(waited);
        Assert.Single(tab.Editor.Saves);
    }

    // One tab of either kind, its rows read, with the members the two kinds name apart.
    private sealed class EditedTab
    {
        private readonly FakeSession _session = new() { TableRows = 3, Script = _ => FakeRun.Rows(3) };
        private readonly FakeTableView _tableView = new();
        private readonly FakeResultEditView _resultView = new();
        private readonly TableTab? _table;
        private readonly QueryTab? _query;

        private EditedTab(bool result)
        {
            if (result)
            {
                _query = new QueryTab(
                    "Query 1",
                    _session,
                    new FakeQueryView(),
                    new FakeResults(),
                    DataModel.Relational,
                    () => new AppSettings(),
                    resultEdits: _resultView);
            }
            else
            {
                _table = new TableTab(
                    _session,
                    _tableView,
                    new FakeResults(),
                    new TableName(null, "Artist"),
                    ObjectKind.Table,
                    () => new AppSettings());
            }
        }

        public IWorkspaceTab Tab => _query is { } query ? query : _table!;

        public FakeTableEditor Editor => _query is null ? _session.TableEditor : _session.ResultEditor;

        public bool CanSave => _query?.CanSaveRows ?? _table!.CanSave;

        public bool HasUnsavedChanges => Tab.HasUnsavedChanges;

        public IReadOnlyList<EditRefusal> Refusals => _query is null ? _tableView.Refusals : _resultView.Refusals;

        public IReadOnlyList<(CoreError Failure, bool Incomplete)> Failures =>
            _query is null ? _tableView.Failures : _resultView.Failures;

        public IReadOnlyList<int> Focused => _query is null ? _tableView.Focused : _resultView.Focused;

        public int SavesAsked => _query is null ? _tableView.SavesAsked.Count : _resultView.SavesAsked.Count;

        public bool ConfirmsDelete
        {
            set => (_tableView.ConfirmsDelete, _resultView.ConfirmsDelete) = (value, value);
        }

        public bool CommitsOpenEdit
        {
            set => (_tableView.CommitsOpenEdit, _resultView.CommitsOpenEdit) = (value, value);
        }

        public static async Task<EditedTab> OpenAsync(bool result)
        {
            var tab = new EditedTab(result);
            await (tab._query?.RunAsync() ?? tab._table!.RunAsync());
            return tab;
        }

        public void OnDeleteAsked(Action asked) => (_tableView.OnDeleteAsked, _resultView.OnDeleteAsked) = (asked, asked);

        public EditRefusal? CommitEdit(string text) =>
            _query is null ? _table!.CommitEdit(0, 1, text) : _query.CommitEdit(0, 1, text);

        public EditRefusal? DeleteRow(int row) =>
            _query is null ? _table!.DeleteRows([row]) : _query.DeleteRows([row]);

        public Task<bool> SaveAsync() => _query?.SaveRowsAsync() ?? _table!.SaveAsync();

        public Task PreviewAsync() => _query?.PreviewRowsAsync() ?? _table!.PreviewAsync();
    }
}
