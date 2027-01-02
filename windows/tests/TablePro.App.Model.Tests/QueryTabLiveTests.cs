using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryTabLiveTests
{
    private static readonly LivePerson Ana = new("acct-ana", "s-1", 2, [new LiveSelection(3, 3)]);

    private readonly QueryMoveFixture _teams = new();
    private readonly FakeQueryView _view = new();
    private readonly FakeLiveView _live;
    private readonly TestClock _clock = new();
    private readonly Queue<Action> _posted = new();

    public QueryTabLiveTests()
    {
        _live = new FakeLiveView(_view);
        _teams.Calls.LiveVaults.Add(QueryMoveFixture.Acme);
    }

    private FakeLiveQuery Core => _teams.Calls.Live!;

    private QueryTab Tab(FakeSession? session = null, string? text = null)
    {
        var origin = TeamQueryOrigin.Of(_teams.Library.Query(QueryMoveFixture.Acme, "q-3")!);
        _view.WholeText = text ?? origin.Query;
        var view = new FileView(_view);
        return new QueryTab(
            "Query 1",
            session ?? new FakeSession(),
            _view,
            new FakeResults(),
            DataModel.Relational,
            () => new AppSettings(),
            files: view,
            teamQuery: origin,
            teams: _teams.Library,
            teamView: view,
            live: new LiveQueryEditing(
                () => Task.FromResult<ITeamCalls>(_teams.Calls),
                _live,
                _posted.Enqueue,
                _clock));
    }

    private async Task<QueryTab> JoinedAsync(FakeSession? session = null)
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab(session);
        await tab.EditTogetherAsync();
        Settle();
        return tab;
    }

    // What waits for the end of a change, or came from the core's thread.
    private void Settle()
    {
        while (_posted.TryDequeue(out var next))
        {
            next();
        }
    }

    private void Others(params LiveEdit[] edits)
    {
        Core.Others(edits);
        _teams.Calls.LiveChanged!();
        Settle();
    }

    private void Becomes(LiveState state)
    {
        Core.Next = state;
        _teams.Calls.LiveChanged!();
        Settle();
    }

    [Fact]
    public async Task NothingIsOpenedBeforeThePersonJoins()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();

        Assert.True(tab.CanEditTogether);
        Assert.Null(_teams.Calls.Live);
        Assert.Null(_live.History);

        await tab.EditTogetherAsync();

        Assert.NotNull(tab.Live!.Session);
        Assert.NotNull(_live.History);
        Assert.Contains($"open live {QueryMoveFixture.Acme} Q-3 SELECT 3", _teams.Calls.Calls);
    }

    [Fact]
    public async Task AVaultWithoutLiveEditingOffersNothing()
    {
        _teams.Calls.LiveVaults.Clear();
        await _teams.Library.RefreshAsync();
        var tab = Tab();

        Assert.False(tab.CanEditTogether);
        await tab.EditTogetherAsync();

        Assert.Null(_teams.Calls.Live);
    }

    [Fact]
    public async Task F6ReachesTheBarBetweenTheEditorAndTheResultsWhileItShows()
    {
        _teams.Calls.LiveVaults.Clear();
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        Assert.Equal([QueryTabPart.Results], tab.PartsAfterTheEditor);

        _teams.Calls.LiveVaults.Add(QueryMoveFixture.Acme);
        await _teams.Library.RefreshAsync();
        Assert.Equal([QueryTabPart.LiveBar, QueryTabPart.Results], tab.PartsAfterTheEditor);

        await tab.EditTogetherAsync();
        Settle();
        Assert.Equal([QueryTabPart.LiveBar, QueryTabPart.Results], tab.PartsAfterTheEditor);
    }

    [Fact]
    public async Task WhatIsTypedGoesToTheCoreAndWhatOthersTypeToTheEditor()
    {
        var tab = await JoinedAsync();

        _live.Type(8, " AS total");
        Others(new LiveEdit(0, 0, "-- Ana\n"));

        Assert.Equal("-- Ana\nSELECT 3 AS total", _view.WholeText);
        Assert.Equal(Core.Text, _view.WholeText);
        Assert.Contains("New 8-0+ AS total", Core.Calls);
        Assert.True(tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task WhatWasTypedWhileItJoinedIsShared()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        _teams.Calls.LiveGate = new TaskCompletionSource();
        var joining = tab.EditTogetherAsync();
        Assert.True(tab.Live!.IsJoining);

        _view.WholeText = "SELECT 33";
        _teams.Calls.LiveGate.SetResult();
        await joining;

        Assert.False(tab.Live.IsJoining);
        Assert.Equal("SELECT 33", Core.Text);
        Assert.Empty(_live.LooseTabs);
    }

    [Fact]
    public async Task ThePersonsOwnTextMovesToATabWhereTheOthersHaveAnother()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab(text: "SELECT mine");
        _teams.Calls.Opens = _ => new FakeLiveQuery("SELECT theirs");

        await tab.EditTogetherAsync();

        Assert.Equal(["SELECT mine"], _live.LooseTabs);
        Assert.Equal("SELECT theirs", _view.WholeText);
        Assert.Equal(new LiveNotice.TextMoved(), tab.Live!.Notice);
        tab.Live.Acknowledge(tab.Live.Notice!);
        Assert.Null(tab.Live.Notice);
    }

    [Fact]
    public async Task ASavedTextTheOthersWentOnFromMovesNowhere()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        _teams.Calls.Opens = _ => new FakeLiveQuery("SELECT theirs");

        await tab.EditTogetherAsync();

        Assert.Empty(_live.LooseTabs);
        Assert.Equal("SELECT theirs", _view.WholeText);
        Assert.Null(tab.Live!.Notice);
    }

    [Fact]
    public async Task ATextTheCoreGivesBackGoesInATabBeforeTheCoreIsTold()
    {
        await JoinedAsync();
        Core.Mine = "SELECT mine";

        Others(new LiveEdit(0, 8, "SELECT theirs"));

        Assert.Equal(["SELECT mine"], _live.LooseTabs);
        Assert.Equal("kept", Core.Calls[^1]);
    }

    [Fact]
    public async Task ATextThatGetsNoTabStaysInTheCoreAndInTheEditor()
    {
        var tab = await JoinedAsync();
        _live.MakesTabs = false;
        Core.Mine = "SELECT 3";

        Others(new LiveEdit(0, 8, "SELECT theirs"));

        Assert.DoesNotContain("kept", Core.Calls);
        Assert.Equal("SELECT 3", _view.WholeText);
        Assert.Null(tab.Live!.Session);
        Assert.Null(_live.History);
        Assert.Equal(new LiveNotice.Ended("sync.live.not_kept", HadJoined: true), tab.Live.Notice);
        Assert.Equal(["leave", "dispose"], Core.Calls[^2..]);
    }

    [Fact]
    public async Task ATextWhoseTabIsntInTheSessionFileStaysInTheCore()
    {
        var tab = await JoinedAsync();
        _live.WritesSession = false;
        Core.Mine = "SELECT 3";

        Others(new LiveEdit(0, 8, "SELECT theirs"));

        Assert.DoesNotContain("kept", Core.Calls);
        Assert.Empty(_live.LooseTabs);
        Assert.Equal("SELECT 3", _view.WholeText);
        Assert.Equal(new LiveNotice.Ended("sync.live.not_kept", HadJoined: true), tab.Live!.Notice);
    }

    [Theory]
    [InlineData(40, 1)]
    [InlineData(4, 9)]
    [InlineData(-1, 1)]
    public async Task AChangeThatDoesntFitTheEditorIsLeftOutAndTheSharedTextGoesOn(int at, int delete)
    {
        await JoinedAsync();
        Core.Gives(new LiveEdit(at, delete, "x"), "SELECT 3, 4");

        _teams.Calls.LiveChanged!();
        Settle();

        Assert.Equal("SELECT 3, 4", _view.WholeText);
    }

    [Fact]
    public async Task AnUndoThatDoesntFitTheEditorTakesTheSharedText()
    {
        await JoinedAsync();
        Core.UndoBecomes = "SELECT 3, 4";
        Core.NextUndo = [new LiveEdit(40, 1, "x")];

        Assert.Empty(_live.History!.Undo()!);
        Settle();

        Assert.Equal("SELECT 3, 4", _view.WholeText);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task APlanThatRunsTheStatementAsksWithSafeModeOff(bool runsStatement)
    {
        var tab = await JoinedAsync(new FakeSession { Statement = (_, _) => new Range(0, 8) });
        _live.Runs = false;
        Core.Others(new LiveEdit(7, 1, "4"));

        var statement = tab.StatementHere();

        Assert.Equal(new TypedStatement("SELECT 4", 0), statement);
        Assert.Equal(!runsStatement, await tab.MayExplainAsync(statement!, new RunGate(false, [], false), runsStatement));
        Assert.Equal(runsStatement ? [LiveRunWarning.JustChanged] : [], _live.Warnings);
    }

    [Fact]
    public async Task APlanDoesntAskAboutAChangeInAnotherStatement()
    {
        var tab = await JoinedAsync(new FakeSession { Statement = (_, _) => new Range(10, 18) });
        Others(new LiveEdit(8, 0, "; SELECT 5"));
        _clock.Pass(LiveQuerySession.FreshFor);
        Others(new LiveEdit(7, 1, "4"));
        _live.Runs = false;

        var statement = tab.StatementHere();

        Assert.Equal(new TypedStatement("SELECT 5", 10), statement);
        Assert.True(await tab.MayExplainAsync(statement!, new RunGate(false, [], false), runsStatement: true));
    }

    [Fact]
    public async Task ATextOfTheSameLengthIsEvenedOutToo()
    {
        await JoinedAsync();
        Core.Gives(new LiveEdit(40, 1, "x"), "SELECT 4");

        _teams.Calls.LiveChanged!();
        Settle();

        Assert.Equal("SELECT 4", _view.WholeText);
    }

    [Fact]
    public async Task AJoinThatCantKeepThePersonsTextLeavesItAlone()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab(text: "SELECT mine");
        _live.MakesTabs = false;
        _teams.Calls.Opens = _ => new FakeLiveQuery("SELECT theirs");

        await tab.EditTogetherAsync();

        Assert.Equal("SELECT mine", _view.WholeText);
        Assert.Null(tab.Live!.Session);
        Assert.Equal(new LiveNotice.Ended("sync.live.not_kept", HadJoined: false), tab.Live.Notice);
        Assert.Contains("leave", Core.Calls);
    }

    [Fact]
    public async Task ARunWarningTakesNoEditTheStatementDoesntHave()
    {
        var tab = await JoinedAsync();
        Core.Others(new LiveEdit(7, 1, "4"));

        Assert.Null(tab.Live!.Session!.RunWarning(0, 8));
        Assert.Equal("SELECT 3", _view.WholeText);

        tab.Live.Session.Sync();
        Assert.Equal(LiveRunWarning.JustChanged, tab.Live.Session.RunWarning(0, 8));
    }

    [Fact]
    public async Task AnAnswerAboutOneSavedTextSettlesNoOther()
    {
        var tab = await JoinedAsync();
        Core.Saved = "SELECT newer";

        Assert.False(tab.Live!.Session!.SettleConflict("SELECT saved", takeSaved: true));

        Assert.Equal("SELECT 3", _view.WholeText);
        Assert.Equal("SELECT newer", tab.Live.Session.ConflictingText);
    }

    [Fact]
    public async Task ARunAsksWhenSomebodyJustChangedTheStatement()
    {
        var session = new FakeSession();
        var tab = await JoinedAsync(session);
        Others(new LiveEdit(7, 1, "4"));
        _live.Runs = false;

        await tab.RunAsync();

        Assert.Equal([LiveRunWarning.JustChanged], _live.Warnings);
        Assert.Empty(session.Editors);
        _clock.Pass(LiveQuerySession.FreshFor);
        await tab.RunAsync();
        Assert.Single(_live.Warnings);
        Assert.Single(session.Editors);
    }

    [Fact]
    public async Task ARunTakesWhatCameBeforeItReadsTheText()
    {
        var tab = await JoinedAsync();
        // The core has it, and its call waits behind the click.
        Core.Others(new LiveEdit(7, 1, "4"));

        await tab.RunAsync();

        Assert.Equal([LiveRunWarning.JustChanged], _live.Warnings);
        Assert.Equal("SELECT 4", tab.LastStatement);
    }

    [Fact]
    public async Task ATextUnderAnOlderKeyAsksUntilThePersonKeepsIt()
    {
        var tab = await JoinedAsync();
        Core.UnderOlderKey = true;
        Others();
        Assert.Equal(new LiveNotice.OlderKey(), tab.Live!.Notice);

        await tab.RunAsync();
        Assert.Equal([LiveRunWarning.OlderKey], _live.Warnings);

        tab.Live.Acknowledge(new LiveNotice.OlderKey());
        Assert.Null(tab.Live.Notice);
        Assert.Contains("decided", Core.Calls);
    }

    [Fact]
    public async Task ASaveTellsTheCoreAndTheLibraryLeavesTheTextAlone()
    {
        var tab = await JoinedAsync();
        _live.Type(8, "3");
        _teams.Calls.SaveDoes = edited => _teams.Calls.Teams =
            [QueryMoveFixture.Team(QueryMoveFixture.Acme, [QueryMoveFixture.Query("Q-3", "Loose", edited.Query)])];

        Assert.True(await tab.SaveAsync());

        Assert.Contains("saves SELECT 33", Core.Calls);
        Assert.Contains("saved changed", Core.Calls);
        Assert.False(tab.IsDirty);

        _teams.Calls.Teams =
            [QueryMoveFixture.Team(QueryMoveFixture.Acme, [QueryMoveFixture.Query("Q-3", "Renamed", "SELECT other")])];
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();

        Assert.Equal("SELECT 33", _view.WholeText);
        Assert.Equal("Renamed", tab.Title);
        Assert.True(tab.IsDirty);
    }

    [Fact]
    public async Task TheSavedTextIsTakenForEveryoneWhereThePersonChoosesIt()
    {
        var tab = await JoinedAsync();
        Core.Saved = "SELECT saved";
        Becomes(new LiveState(new LivePhase.Together()) { Conflict = true });
        Assert.Equal(new LiveNotice.Conflict(), tab.Live!.Notice);

        Assert.True(tab.Live.Session!.SettleConflict("SELECT saved", takeSaved: true));

        Assert.Equal("SELECT saved", _view.WholeText);
        Assert.Equal("SELECT saved", Core.Text);
    }

    [Fact]
    public async Task UndoChangesWhatTheCoreSays()
    {
        await JoinedAsync();
        _live.Type(8, "3");
        Core.NextUndo = [new LiveEdit(8, 1, string.Empty)];

        var edits = _live.History!.Undo();

        Assert.Equal(new Editor.Model.SharedEdit(8, 1, string.Empty), Assert.Single(edits!));
    }

    [Fact]
    public async Task AQueryThatEndsKeepsItsTextAndSaysWhy()
    {
        var tab = await JoinedAsync();
        _live.Type(8, "3");

        Becomes(new LiveState(new LivePhase.Stopped("sync.not_found", CanJoinAgain: false)));

        Assert.Null(tab.Live!.Session);
        Assert.Null(_live.History);
        Assert.Equal("SELECT 33", _view.WholeText);
        Assert.Equal(new LiveNotice.Ended("sync.not_found", HadJoined: true), tab.Live.Notice);
        Assert.Equal(["leave", "dispose"], Core.Calls[^2..]);
    }

    [Fact]
    public async Task OneThatStoppedCanJoinAgain()
    {
        var tab = await JoinedAsync();

        Becomes(new LiveState(new LivePhase.Stopped("sync.live.split", CanJoinAgain: true)));

        Assert.Equal(new LiveNotice.Stopped("sync.live.split", HadJoined: true), tab.Live!.Notice);
        tab.Live.Session!.JoinAgain();
        Assert.Contains("join again", Core.Calls);
    }

    // The server can say no before the library was read again, and after.
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task WhoeverLostTheVaultKeepsTheTextAndHasNothingToJoin(bool readsFirst)
    {
        var tab = await JoinedAsync();
        _live.Type(8, "3");
        var stopped = new LiveState(new LivePhase.Stopped("sync.not_found", CanJoinAgain: true));
        if (!readsFirst)
        {
            Becomes(stopped);
            Assert.Equal(new LiveNotice.Stopped("sync.not_found", HadJoined: true), tab.Live!.Notice);
        }

        var before = _teams.Calls.Teams;
        _teams.Calls.Teams = [.. before.Where(team => team.TeamId != QueryMoveFixture.Acme)];
        _teams.Calls.LiveVaults.Clear();
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();
        if (readsFirst)
        {
            Assert.NotNull(tab.Live!.Session);
            Becomes(stopped);
        }

        Assert.Equal(new LiveNotice.Ended("sync.live.no_access", HadJoined: true), tab.Live!.Notice);
        Assert.Null(tab.Live.Session);
        Assert.False(tab.ShowsLiveBar);
        Assert.Equal("SELECT 33", _view.WholeText);

        // Also for somebody who may only read from here on.
        _teams.Calls.Teams = before;
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();
        Assert.Null(tab.Live.Notice);
    }

    // Somebody who was taken out presses Edit together before the library was read again.
    [Fact]
    public async Task ANoticeStopsOfferingAnotherTryOnceTheVaultIsGone()
    {
        var tab = await JoinedAsync();
        Becomes(new LiveState(new LivePhase.Stopped("sync.not_found", CanJoinAgain: false)));
        var notice = tab.Live!.Notice;
        Assert.True(tab.OffersLiveAgain);

        _teams.Calls.LiveVaults.Clear();
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();

        Assert.Equal(notice, tab.Live.Notice);
        Assert.False(tab.OffersLiveAgain);
    }

    [Fact]
    public async Task AStoppedSessionEndsWithItsReasonWhereTheVaultOnlyTakesNoWrites()
    {
        var tab = await JoinedAsync();
        Becomes(new LiveState(new LivePhase.Stopped("sync.live.refused", CanJoinAgain: true)));

        _teams.Calls.LiveVaults.Clear();
        await _teams.Library.RefreshAsync();
        tab.FollowTeamQuery();

        Assert.Equal(new LiveNotice.Ended("sync.live.refused", HadJoined: true), tab.Live!.Notice);
    }

    [Fact]
    public async Task OneThatTakesTooLongToJoinSaysSoUntilItIsIn()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        await tab.EditTogetherAsync();
        Becomes(new LiveState(new LivePhase.CatchingUp()));
        Assert.Null(tab.Live!.Notice);

        Becomes(new LiveState(new LivePhase.Stopped("sync.server", CanJoinAgain: true)));
        Assert.Equal(new LiveNotice.Stopped("sync.server", HadJoined: true), tab.Live.Notice);

        Becomes(new LiveState(new LivePhase.Together()));
        Assert.Null(tab.Live.Notice);
        Assert.NotNull(tab.Live.Session);
    }

    [Fact]
    public async Task AJoinThatFailsSaysWhyAndStartsOverOnRequest()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        _teams.Calls.Fails["open"] = SyncErrors.Of("sync.live.snapshot");

        await tab.EditTogetherAsync();

        Assert.Equal(new LiveNotice.Ended("sync.live.snapshot", HadJoined: false), tab.Live!.Notice);
        await tab.StartOverTogetherAsync();
        Assert.Contains($"start over {QueryMoveFixture.Acme} Q-3", _teams.Calls.Calls);
        Assert.NotNull(tab.Live.Session);
        Assert.Null(tab.Live.Notice);
    }

    [Fact]
    public async Task AClosedTabLeavesAlsoWhileItJoins()
    {
        await _teams.Library.RefreshAsync();
        var tab = Tab();
        _teams.Calls.LiveGate = new TaskCompletionSource();
        var joining = tab.EditTogetherAsync();

        await tab.CloseAsync();
        _teams.Calls.LiveGate.SetResult();
        await joining;

        Assert.Null(tab.Live!.Session);
        Assert.Null(_live.History);
        Assert.Contains("leave", Core.Calls);
    }

    [Fact]
    public async Task ThePeopleShowInTheEditorUntilThePersonLeaves()
    {
        var tab = await JoinedAsync();
        Becomes(new LiveState(new LivePhase.Together()) { People = [Ana] });
        Assert.Equal([Ana], _live.People);

        tab.Live!.Leave();

        Assert.Empty(_live.People);
        Assert.Null(tab.Live.Notice);
        Assert.Contains("leave", Core.Calls);
    }

    private sealed class FileView(FakeQueryView view) : IQueryFileView, ITeamQueryView
    {
        public void ReplaceText(string text) => view.WholeText = text;

        public Task<string?> PickSavePathAsync(string suggestedName, string? folder) => Task.FromResult<string?>(null);

        public Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave) =>
            Task.FromResult(SaveBeforeClose.DontSave);

        public Task<SaveOverChange> AskSaveOverChangeAsync(string path) => Task.FromResult(SaveOverChange.Cancel);

        public void ShowDiskChange(DiskChange change)
        {
        }

        public Task ShowSaveFailedAsync(string path, Exception failure) => Task.CompletedTask;

        public Task ShowReloadFailedAsync(string path, Exception failure) => Task.CompletedTask;

        public Task ResolveTeamConflictsAsync() => Task.CompletedTask;

        public Task<bool> ShowTeamSaveFailedAsync(string name, string code, Func<string> text) => Task.FromResult(false);

        public void ShowTeamSaveWaits(string? code)
        {
        }
    }
}
