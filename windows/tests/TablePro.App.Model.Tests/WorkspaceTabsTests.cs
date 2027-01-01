using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class WorkspaceTabsTests
{
    private readonly FakeStrip _strip = new();
    private readonly WorkspaceTabs<FakeTab> _tabs;

    public WorkspaceTabsTests()
    {
        _tabs = new WorkspaceTabs<FakeTab>(_strip);
    }

    [Fact]
    public async Task ATabHoldingATransactionAsksFirstAndStaysWhenTheAnswerIsNo()
    {
        var held = new FakeTab("Query 1") { Transaction = TransactionState.InTransaction };
        _strip.Tabs.Add(held);
        _strip.Answer = _ => false;

        await _tabs.CloseAsync(held);

        Assert.Equal<string>(["Query 1"], _strip.Asked);
        Assert.Equal(0, held.Closes);
        Assert.Single(_strip.Tabs);
        Assert.Equal(0, _tabs.ClosedCount);
    }

    [Fact]
    public async Task AClosedTabIsKeptAtItsPlaceToReopenAndTheLastOneEmptiesTheStrip()
    {
        var first = new FakeTab("Query 1");
        var second = new FakeTab("Artist", TabKind.Table) { Transaction = TransactionState.Failed };
        _strip.Tabs.AddRange([first, second]);
        var emptied = 0;
        _tabs.Emptied += (_, _) => emptied++;

        await _tabs.CloseAsync(second);

        Assert.Equal(1, second.Closes);
        Assert.Equal<string>(["Artist"], _strip.Asked);
        Assert.Equal(0, emptied);

        await _tabs.CloseAsync(first);

        Assert.Empty(_strip.Tabs);
        Assert.Equal(1, emptied);
        Assert.Equal(new ClosedTab(first.Snapshot(), 0), _tabs.TakeClosed());
        Assert.Equal(new ClosedTab(second.Snapshot(), 1), _tabs.TakeClosed());
        Assert.Null(_tabs.TakeClosed());
    }

    [Fact]
    public async Task ARestoreDropsWhatWaitedForTheOldDatabaseWithoutAsking()
    {
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true, HasDatabaseChanges = true };
        var closed = new FakeTab("Album", TabKind.Table) { Recovered = new SavedEdits() };
        _strip.Tabs.AddRange([edited, closed]);
        await _tabs.CloseAsync(closed);
        var pending = WithADrop();
        Assert.True(_tabs.HasDatabaseChanges);

        await _tabs.RestoreAsync(
            () =>
            {
                Assert.True(edited.HasDatabaseChanges);
                Assert.False(pending.IsEmpty);
                return Task.CompletedTask;
            },
            pending);

        Assert.False(_tabs.HasDatabaseChanges);
        Assert.True(pending.IsEmpty);
        Assert.Null(_tabs.TakeClosed()?.Tab.Edits);
        Assert.Equal(0, edited.CloseQuestions);
        Assert.Equal<FakeTab>([edited], _strip.Tabs);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ARestoreThatStoppedOrFailedKeepsWhatWaits(bool stopped)
    {
        var edited = new FakeTab("Artist", TabKind.Table) { HasDatabaseChanges = true };
        _strip.Tabs.Add(edited);
        var pending = WithADrop();
        Exception failure = stopped
            ? new OperationCanceledException()
            : new TableProException(Errors.Of("driver.not_a_database"));

        var thrown = await Record.ExceptionAsync(() => _tabs.RestoreAsync(() => Task.FromException(failure), pending));

        Assert.Same(failure, thrown);
        Assert.True(edited.HasDatabaseChanges);
        Assert.Equal(1, pending.Count);
    }

    private static PendingCatalogChanges WithADrop()
    {
        var pending = new PendingCatalogChanges();
        var table = new TableName(null, "Genre");
        pending.Stage(
            new PendingObject(null, "Genre", ObjectKind.Table),
            new CatalogOperation.DropTable(table, Cascade: false));
        return pending;
    }

    [Fact]
    public async Task ATabOfADroppedTableClosesWithoutAskingAndIsNotKeptToReopen()
    {
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true, ClosesUnsaved = false };
        _strip.Tabs.Add(edited);
        var emptied = 0;
        _tabs.Emptied += (_, _) => emptied++;

        await _tabs.DiscardAsync(edited);

        Assert.Equal(1, edited.Closes);
        Assert.Empty(_strip.Asked);
        Assert.Empty(_strip.Tabs);
        Assert.Equal(0, _tabs.ClosedCount);
        Assert.Equal(1, emptied);
    }

    [Fact]
    public async Task ASecondCloseWhileTheFirstIsClosingTheTabDoesNothing()
    {
        var closing = new Gate();
        var tab = new FakeTab("Query 1") { Closing = closing };
        _strip.Tabs.Add(tab);

        var first = _tabs.CloseAsync(tab);
        await _tabs.CloseAsync(tab);
        var waited = !first.IsCompleted;
        closing.Open();
        await first;

        Assert.True(waited);
        Assert.Equal(1, tab.Closes);
        Assert.Empty(_strip.Tabs);
        Assert.Equal(1, _tabs.ClosedCount);
    }

    // A tab leaves the window only while nothing closes, and the close has let go of its tab by the time it says so.
    [Fact]
    public async Task ACloseSaysItStartedAndEndsOnlyOnceItsTabLeftTheStrip()
    {
        var closing = new Gate();
        var tab = new FakeTab("Query 1") { Closing = closing };
        var other = new FakeTab("Query 2");
        _strip.Tabs.AddRange([tab, other]);
        var seen = new List<string>();
        _tabs.ClosingChanged += (_, _) => seen.Add($"{_tabs.IsClosing} {_strip.Tabs.Count}");
        _tabs.Emptied += (_, _) => seen.Add("emptied");

        var close = _tabs.CloseAsync(tab);
        await closing.Reached;

        Assert.True(_tabs.IsClosing);
        Assert.Equal<string>(["True 2"], seen);

        closing.Open();
        await close;

        Assert.False(_tabs.IsClosing);
        Assert.Equal<string>(["True 2", "False 1"], seen);

        await _tabs.DiscardAsync(other);

        Assert.Equal<string>(["True 2", "False 1", "True 1", "False 0", "emptied"], seen);
    }

    [Fact]
    public async Task ACloseAnsweredNoEndsWithItsTabStillThere()
    {
        var held = new FakeTab("Query 1") { Transaction = TransactionState.InTransaction };
        _strip.Tabs.Add(held);
        _strip.Answer = _ => false;
        var seen = new List<bool>();
        _tabs.ClosingChanged += (_, _) => seen.Add(_tabs.IsClosing);

        await _tabs.CloseAsync(held);

        Assert.Equal<bool>([true, false], seen);
        Assert.Same(held, Assert.Single(_strip.Tabs));
    }

    [Fact]
    public async Task AStartHandlerThatThrowsEndsTheCloseSoATryAfterItClosesTheTab()
    {
        var tab = new FakeTab("Query 1");
        _strip.Tabs.Add(tab);
        var ends = 0;
        var throws = true;
        _tabs.ClosingChanged += (_, _) =>
        {
            if (_tabs.IsClosing && throws)
            {
                throws = false;
                throw new InvalidOperationException("refresh failed");
            }

            if (!_tabs.IsClosing)
            {
                ends++;
            }
        };

        await Assert.ThrowsAsync<InvalidOperationException>(() => _tabs.CloseAsync(tab));

        Assert.False(_tabs.IsClosing);
        Assert.Equal(1, ends);
        Assert.Equal(0, tab.Closes);
        Assert.Single(_strip.Tabs);

        await _tabs.CloseAsync(tab);

        Assert.Equal(1, tab.Closes);
        Assert.Empty(_strip.Tabs);
        Assert.Equal(2, ends);
    }

    // A window a tab was moved into closes with its last tab, so a failed refresh at the end must not leave it open.
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task AnEndHandlerThatThrowsStillSaysTheStripIsEmpty(bool discard)
    {
        var tab = new FakeTab("Query 1");
        _strip.Tabs.Add(tab);
        var emptied = 0;
        _tabs.Emptied += (_, _) => emptied++;
        _tabs.ClosingChanged += (_, _) =>
        {
            if (!_tabs.IsClosing)
            {
                throw new InvalidOperationException("refresh failed");
            }
        };

        await Assert.ThrowsAsync<InvalidOperationException>(() => discard ? _tabs.DiscardAsync(tab) : _tabs.CloseAsync(tab));

        Assert.Empty(_strip.Tabs);
        Assert.False(_tabs.IsClosing);
        Assert.Equal(1, emptied);
    }

    [Fact]
    public async Task ConfirmingAWindowsCloseShowsEachHeldTabAndStopsAtTheFirstNo()
    {
        var idle = new FakeTab("Query 1");
        var held = new FakeTab("Query 2") { Transaction = TransactionState.InTransaction };
        var failed = new FakeTab("Query 3") { Transaction = TransactionState.Failed };
        _strip.Tabs.AddRange([idle, held, failed]);
        _strip.Answer = tab => ReferenceEquals(tab, held);
        var confirmed = new HashSet<IWorkspaceTab>();

        Assert.True(_tabs.HasUnconfirmed(confirmed));
        Assert.False(await _tabs.ConfirmCloseAsync(confirmed));

        Assert.Equal<FakeTab>([held, failed], _strip.Selected);
        Assert.Same(held, Assert.Single(confirmed));

        _strip.Answer = _ => true;

        Assert.True(await _tabs.ConfirmCloseAsync(confirmed));
        Assert.False(_tabs.HasUnconfirmed(confirmed));
        Assert.Equal(0, idle.Closes);
    }

    [Fact]
    public async Task ATabWithUnsavedChangesShowsAndAsksBeforeItClosesAndStaysOnANo()
    {
        var other = new FakeTab("Query 1");
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true, ClosesUnsaved = false };
        _strip.Tabs.AddRange([other, edited]);

        await _tabs.CloseAsync(edited);

        Assert.Same(edited, Assert.Single(_strip.Selected));
        Assert.Equal(1, edited.CloseQuestions);
        Assert.Equal(0, edited.Closes);
        Assert.Equal(2, _strip.Tabs.Count);
        Assert.Empty(_strip.Asked);

        edited.ClosesUnsaved = true;
        await _tabs.CloseAsync(edited);

        Assert.Equal(1, edited.Closes);
        Assert.Same(other, Assert.Single(_strip.Tabs));
    }

    // Another connection's tab has no window to ask in until it shows.
    [Fact]
    public async Task ATabHoldingATransactionShowsBeforeItsQuestion()
    {
        var held = new FakeTab("Query 1") { Transaction = TransactionState.InTransaction };
        _strip.Tabs.Add(held);
        var shown = false;
        _strip.Answer = tab => shown = _strip.Selected.Contains(tab);

        await _tabs.CloseAsync(held);

        Assert.True(shown);
        Assert.Empty(_strip.Tabs);
    }

    [Fact]
    public async Task ClosingTheOthersKeepsTheTabAndEachIsKeptToReopen()
    {
        var kept = new FakeTab("Query 2");
        _strip.Tabs.AddRange([new FakeTab("Query 1"), kept, new FakeTab("Query 3")]);

        Assert.True(_tabs.HasOthers(kept));
        await _tabs.CloseOthersAsync(kept);

        Assert.Same(kept, Assert.Single(_strip.Tabs));
        Assert.False(_tabs.HasOthers(kept));
        Assert.Equal(2, _tabs.ClosedCount);
    }

    [Fact]
    public async Task ClosingToTheRightLeavesTheTabAndThoseBeforeIt()
    {
        var first = new FakeTab("Query 1");
        var second = new FakeTab("Query 2");
        var last = new FakeTab("Query 3");
        _strip.Tabs.AddRange([first, second, last]);

        Assert.False(_tabs.HasToTheRight(last));
        await _tabs.CloseToTheRightAsync(first);

        Assert.Same(first, Assert.Single(_strip.Tabs));
        Assert.False(_tabs.HasToTheRight(first));
    }

    [Fact]
    public async Task EveryTabOneCommandClosesCanBeReopened()
    {
        var kept = new FakeTab("Query 0");
        _strip.Tabs.Add(kept);
        _strip.Tabs.AddRange(Enumerable.Range(1, ClosedTabs.Limit + 5).Select(number => new FakeTab($"Query {number}")));

        await _tabs.CloseOthersAsync(kept);

        Assert.Equal(ClosedTabs.Limit + 5, _tabs.ClosedCount);

        await _tabs.CloseAsync(kept);

        Assert.Equal(ClosedTabs.Limit, _tabs.ClosedCount);
        Assert.Equal("Query 0", _tabs.TakeClosed()?.Tab.Title);
        Assert.Equal($"Query {ClosedTabs.Limit + 5}", _tabs.TakeClosed()?.Tab.Title);
    }

    [Fact]
    public async Task ATabThatIsClosingClosesNoOthers()
    {
        var held = new FakeTab("Query 1") { Transaction = TransactionState.InTransaction };
        _strip.Tabs.AddRange([held, new FakeTab("Query 2")]);
        bool? offered = null;
        _strip.Answer = _ =>
        {
            offered = _tabs.HasOthers(held) || _tabs.HasToTheRight(held);
            return true;
        };

        await _tabs.CloseAsync(held);
        await _tabs.CloseOthersAsync(held);

        Assert.False(offered);
        Assert.Single(_strip.Tabs);
    }

    [Fact]
    public async Task ACancelledQuestionEndsClosingTheRest()
    {
        var kept = new FakeTab("Query 1");
        var closed = new FakeTab("Query 2");
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true, ClosesUnsaved = false };
        var last = new FakeTab("Query 3");
        _strip.Tabs.AddRange([kept, closed, edited, last]);

        await _tabs.CloseOthersAsync(kept);

        Assert.Equal<FakeTab>([kept, edited, last], _strip.Tabs);
        Assert.Equal(1, edited.CloseQuestions);
        Assert.Equal(0, last.Closes);
    }

    [Fact]
    public async Task ACommandDoesNothingWhileAnotherClosesItsTabs()
    {
        var closing = new Gate();
        var first = new FakeTab("Query 1");
        var slow = new FakeTab("Query 2") { Closing = closing };
        var last = new FakeTab("Query 3");
        _strip.Tabs.AddRange([first, slow, last]);

        var earlier = _tabs.CloseOthersAsync(first);
        Assert.False(_tabs.HasOthers(last));
        await _tabs.CloseOthersAsync(last);
        closing.Open();
        await earlier;

        Assert.Same(first, Assert.Single(_strip.Tabs));
    }

    [Fact]
    public async Task ClosingTheKeptTabMeanwhileLeavesTheRest()
    {
        var closing = new Gate();
        var kept = new FakeTab("Query 1");
        var last = new FakeTab("Query 3");
        _strip.Tabs.AddRange([kept, new FakeTab("Query 2") { Closing = closing }, last]);

        var others = _tabs.CloseOthersAsync(kept);
        await _tabs.CloseAsync(kept);
        closing.Open();
        await others;

        Assert.Same(last, Assert.Single(_strip.Tabs));
    }

    [Fact]
    public async Task ATabAlreadyClosingDoesNotStopTheRest()
    {
        var closing = new Gate();
        var kept = new FakeTab("Query 1");
        var slow = new FakeTab("Query 2") { Closing = closing };
        _strip.Tabs.AddRange([kept, slow, new FakeTab("Query 3")]);
        var first = _tabs.CloseAsync(slow);

        await _tabs.CloseToTheRightAsync(kept);

        Assert.Equal<FakeTab>([kept, slow], _strip.Tabs);

        closing.Open();
        await first;

        Assert.Equal(1, slow.Closes);
        Assert.Same(kept, Assert.Single(_strip.Tabs));
    }

    [Fact]
    public async Task ConfirmingAWindowsCloseAsksAboutUnsavedChangesTooAndAnsweredTabsAreNotAskedAgain()
    {
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true };
        var held = new FakeTab("Query 1") { Transaction = TransactionState.InTransaction };
        _strip.Tabs.AddRange([edited, held]);
        var confirmed = new HashSet<IWorkspaceTab>();

        Assert.True(_tabs.HasUnconfirmed(confirmed));
        Assert.True(await _tabs.ConfirmCloseAsync(confirmed));

        Assert.Equal<FakeTab>([edited, held], _strip.Selected);
        Assert.Equal(1, edited.CloseQuestions);
        Assert.Equal<string>(["Query 1"], _strip.Asked);
        Assert.False(_tabs.HasUnconfirmed(confirmed));

        edited.ClosesUnsaved = false;
        Assert.True(await _tabs.ConfirmCloseAsync(confirmed));
        Assert.Equal(1, edited.CloseQuestions);
    }

    [Fact]
    public void ASignOutWaitsOnUnsavedChangesAndHeldTransactionsAlone()
    {
        var running = new FakeTab("Query 1") { IsRunning = true };
        _strip.Tabs.Add(running);

        Assert.Equal(PendingWork.None, _tabs.Pending());

        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true };
        _strip.Tabs.Add(edited);

        Assert.Equal(new PendingWork(UnsavedChanges: true, HeldTransaction: false), _tabs.Pending());

        _strip.Tabs.Add(new FakeTab("Query 2") { Transaction = TransactionState.Failed });

        Assert.Equal(new PendingWork(UnsavedChanges: true, HeldTransaction: true), _tabs.Pending());
    }

    [Fact]
    public void EveryWorkspacesPendingWorkAddsUp()
    {
        var edits = new PendingWork(UnsavedChanges: true, HeldTransaction: false);
        var transaction = new PendingWork(UnsavedChanges: false, HeldTransaction: true);
        var large = edits with { OutgrowsSession = true };

        Assert.Equal(edits, PendingWork.None.Combine(edits).Combine(PendingWork.None));
        Assert.Equal(new PendingWork(UnsavedChanges: true, HeldTransaction: true), edits.Combine(transaction));
        Assert.Equal(new PendingWork(true, true, OutgrowsSession: true), transaction.Combine(large));
    }

    [Fact]
    public async Task MakingTheConnectionReadOnlyAsksWithoutSaveAndAClosedTabAsksWithIt()
    {
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true };
        _strip.Tabs.Add(edited);

        Assert.True(await _tabs.ConfirmCloseAsync(new HashSet<IWorkspaceTab>(), offerSave: false));
        Assert.False(edited.OfferedSave);

        await _tabs.CloseAsync(edited);
        Assert.True(edited.OfferedSave);
    }

    [Fact]
    public async Task AFailedSaveBeforeAWindowsCloseKeepsEveryTab()
    {
        var edited = new FakeTab("Artist", TabKind.Table) { HasUnsavedChanges = true, ClosesUnsaved = false };
        var held = new FakeTab("Query 1") { Transaction = TransactionState.InTransaction };
        _strip.Tabs.AddRange([edited, held]);

        Assert.False(await _tabs.ConfirmCloseAsync(new HashSet<IWorkspaceTab>()));

        Assert.Empty(_strip.Asked);
        Assert.Equal(0, edited.Closes);
    }

    [Fact]
    public void OnlyARunningQueryTabIsAskedAboutBeforeAClose()
    {
        var running = new FakeTab("Query 1") { IsRunning = true };
        var loading = new FakeTab("Artist", TabKind.Table) { IsRunning = true };
        _strip.Tabs.AddRange([running, loading, new FakeTab("Query 2")]);

        Assert.Same(running, Assert.Single(_tabs.RunningQueries()));
    }

    [Fact]
    public void AQueryRunningOrAPageLoadingKeepsTheWorkspaceBusy()
    {
        var idle = new FakeTab("Query 1");
        var loading = new FakeTab("Artist", TabKind.Table);
        _strip.Tabs.AddRange([idle, loading]);

        Assert.False(_tabs.AnyRunning);

        loading.IsRunning = true;

        Assert.True(_tabs.AnyRunning);
    }

    [Fact]
    public async Task AClosedWindowsTabsReopenInTheirOrderAndOnlyADisconnectForgetsThem()
    {
        _tabs.KeepClosed([new SessionTab { Title = "Query 1" }, new SessionTab { Title = "Query 2" }]);

        Assert.Equal("Query 1", _tabs.TakeClosed()?.Tab.Title);

        var open = new FakeTab("Query 3");
        _strip.Tabs.Add(open);
        await _tabs.CloseAllAsync(keepClosed: true);

        Assert.Equal(1, open.Closes);
        Assert.Equal(1, _tabs.ClosedCount);

        await _tabs.CloseAllAsync(keepClosed: false);

        Assert.Equal(0, _tabs.ClosedCount);
    }

    [Fact]
    public async Task AClosedQueryTabKeepsItsTypedNameApartFromItsNumberToReopen()
    {
        var strip = new QueryStrip();
        var tabs = new WorkspaceTabs<QueryTab>(strip);
        var tab = new QueryTab(
            "Query 2",
            new FakeSession(),
            new FakeQueryView(),
            new FakeResults(),
            DataModel.Relational,
            () => new AppSettings());
        tab.Rename("Monthly report");
        strip.Tabs.Add(tab);

        await tabs.CloseAsync(tab);

        var closed = tabs.TakeClosed()!.Tab;
        Assert.Equal(("Query 2", "Monthly report"), (closed.Title, closed.CustomTitle));
    }

    // Ctrl+T gives the lowest free number, so a tab closed and reopened after it would read the same.
    [Fact]
    public void AReopenedTabWhoseNumberWasTakenMeanwhileTakesTheNextFreeOne()
    {
        var taken = new HashSet<string> { "Query 1", "Query 2" };
        var plain = new SessionTab { Kind = TabKind.Query, Title = "Query 2", Sql = "select 2" };
        var named = plain with { CustomTitle = "Monthly report" };

        var renamed = QueryTitles.Reopened(named, taken, "Query {0}");

        Assert.Equal("Query 3", QueryTitles.Reopened(plain, taken, "Query {0}").Title);
        Assert.Equal(("Query 3", "Monthly report", "select 2"), (renamed.Title, renamed.CustomTitle, renamed.Sql));
        Assert.Same(plain, QueryTitles.Reopened(plain, new HashSet<string> { "Query 1" }, "Query {0}"));
    }

    // A file names its tab, and a title the app did not number is no number to give back.
    [Fact]
    public void AReopenedTabKeepsATitleItsNumberDidNotWrite()
    {
        var taken = new HashSet<string> { "Query 2", "report.sql", "Report" };
        SessionTab[] kept =
        [
            new() { Kind = TabKind.Query, Title = "report.sql", FilePath = @"C:\sql\report.sql" },
            new() { Kind = TabKind.Query, Title = "Query 2", FilePath = @"C:\sql\Query 2" },
            new() { Kind = TabKind.Query, Title = "Report" },
            new() { Kind = TabKind.Table, Title = "Query 2", Table = "Query 2" },
        ];

        Assert.All(kept, tab => Assert.Same(tab, QueryTitles.Reopened(tab, taken, "Query {0}")));
    }
}

internal sealed class QueryStrip : IWorkspaceTabsView<QueryTab>
{
    public List<QueryTab> Tabs { get; } = [];

    public IReadOnlyList<QueryTab> Items => [.. Tabs];

    public IWorkspaceTab? ContentOf(QueryTab item) => item;

    public void SelectTab(QueryTab item)
    {
    }

    public Task<bool> ConfirmCloseHeldAsync(IWorkspaceTab tab) => Task.FromResult(true);

    public void Remove(QueryTab item) => Tabs.Remove(item);
}

internal sealed class FakeTab(string title, TabKind kind = TabKind.Query) : IWorkspaceTab
{
    public string Title { get; } = title;

    public TabKind Kind { get; } = kind;

    public bool IsRunning { get; set; }

    public TransactionState Transaction { get; set; }

    public bool HasUnsavedChanges { get; set; }

    // The answer its own question gives: Save that saved, or Don't save, against Cancel or a failed save.
    public bool ClosesUnsaved { get; set; } = true;

    public bool HasDatabaseChanges { get; set; }

    public Task DropDatabaseChangesAsync()
    {
        HasDatabaseChanges = false;
        return Task.CompletedTask;
    }

    // Recovered edits its snapshot carries, as a table tab's does.
    public SavedEdits? Recovered { get; init; }

    public Gate? Closing { get; set; }

    public int Closes { get; private set; }

    public int CloseQuestions { get; private set; }

    public bool? OfferedSave { get; private set; }

    public Task<bool> ConfirmCloseAsync(bool offerSave)
    {
        CloseQuestions++;
        OfferedSave = offerSave;
        return Task.FromResult(ClosesUnsaved);
    }

    public SessionTab Snapshot() => new() { Kind = Kind, Title = Title, Edits = Recovered };

    public SessionTab WithPendingWork(SessionTab snapshot) => snapshot;

    public async Task CloseAsync()
    {
        Closes++;
        if (Closing is { } closing)
        {
            await closing.PassAsync(CancellationToken.None);
        }
    }
}

internal sealed class FakeStrip : IWorkspaceTabsView<FakeTab>
{
    public List<FakeTab> Tabs { get; } = [];

    public List<FakeTab> Selected { get; } = [];

    public List<string> Asked { get; } = [];

    public Func<IWorkspaceTab, bool> Answer { get; set; } = _ => true;

    public IReadOnlyList<FakeTab> Items => [.. Tabs];

    public IWorkspaceTab? ContentOf(FakeTab item) => item;

    public void SelectTab(FakeTab item) => Selected.Add(item);

    public Task<bool> ConfirmCloseHeldAsync(IWorkspaceTab tab)
    {
        Asked.Add(tab.Title);
        return Task.FromResult(Answer(tab));
    }

    public void Remove(FakeTab item) => Tabs.Remove(item);
}
