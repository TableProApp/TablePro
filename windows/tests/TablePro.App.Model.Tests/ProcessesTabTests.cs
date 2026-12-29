using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ProcessesTabTests
{
    private static readonly ServerProcessInfo Report = Process("7", "a", "SELECT report", seconds: 90);
    private static readonly ServerProcessInfo Stopped = Process("7", "a", "SELECT report", seconds: 0, activity: ProcessActivity.Idle);
    private static readonly ServerProcessInfo Idle = Process("8", "b", "COMMIT", seconds: 5, activity: ProcessActivity.Idle);
    private static readonly ServerProcessInfo Backup = Process("30", "c", "COPY orders", seconds: 4_000, user: "backup");

    private readonly FakeSession _session = new();
    private readonly FakeServer _server = new();
    private readonly FakeView _view = new();
    private readonly ProcessesTab _tab;

    public ProcessesTabTests()
    {
        _server.Lists.Enqueue([Backup, Report, Idle]);
        _tab = new ProcessesTab(_session, _view, _server, "Server processes", TimeSpan.Zero);
        _view.Tab = _tab;
    }

    [Fact]
    public async Task TheFirstReadShowsTheServersOrderAndPicksNothing()
    {
        await _tab.LoadAsync();

        Assert.Equal<string>(["reading", "list 30 7 8"], _view.Shown);
        Assert.Null(_tab.Selected);
        Assert.False(_tab.CanAct(ProcessAction.Terminate));
        Assert.False(_tab.IsRunning);
    }

    [Fact]
    public async Task ACellReadsAsTheEngineSaysItAndAMissingValueIsBlank()
    {
        await _tab.LoadAsync();

        Assert.Equal<string?>(["30", "backup", "", "1:06:40", "COPY orders"], _tab.Cells(Backup));
        Assert.Equal("0:05", ProcessesTab.DurationText(5));
        Assert.Equal("1:30", ProcessesTab.DurationText(90));
        Assert.Equal("49:00:01", ProcessesTab.DurationText((49 * 3_600) + 1));
    }

    [Fact]
    public async Task OpenTransactionsSortAsNumbersAndAreBlankWhereTheEngineCountsNone()
    {
        await _tab.LoadAsync();
        _server.Columns = [ProcessColumn.Id, ProcessColumn.OpenTransactions];
        _server.Lists.Enqueue([Report with { OpenTransactions = 10 }, Idle with { OpenTransactions = 9 }, Backup]);
        await _tab.LoadAsync();

        _tab.Sort(new ProcessOrder(ProcessColumn.OpenTransactions, Ascending: false));

        Assert.Equal<string?>(["10", "9", ""], _tab.Rows.Select(row => _tab.Cells(row)[1]));
    }

    [Fact]
    public async Task ADurationSortsByItsSecondsAndTheOrderOutlivesARefresh()
    {
        await _tab.LoadAsync();

        _tab.Sort(new ProcessOrder(ProcessColumn.Seconds, Ascending: true));
        Assert.Equal<string>(["8", "7", "30"], _tab.Rows.Select(row => row.Id));

        _server.Lists.Enqueue([Backup, Idle, Report with { Seconds = 1 }]);
        await _tab.LoadAsync();
        Assert.Equal<string>(["7", "8", "30"], _tab.Rows.Select(row => row.Id));

        _tab.Sort(null);
        Assert.Equal<string>(["30", "8", "7"], _tab.Rows.Select(row => row.Id));
    }

    [Fact]
    public async Task IdsSortNumericallyWhenBothAreNumbersAndOrdinallyOtherwise()
    {
        await _tab.LoadAsync();
        _tab.Sort(new ProcessOrder(ProcessColumn.Id, Ascending: true));
        Assert.Equal<string>(["7", "8", "30"], _tab.Rows.Select(row => row.Id));

        var hexA = Process("18f40a", "h1", "SELECT 1", seconds: 1);
        var hexB = Process("18f40B", "h2", "SELECT 2", seconds: 2);
        var hexC = Process("09a001", "h3", "SELECT 3", seconds: 3);
        _server.Lists.Enqueue([hexB, hexA, hexC]);
        await _tab.LoadAsync();
        Assert.Equal<string>(["09a001", "18f40B", "18f40a"], _tab.Rows.Select(row => row.Id));
    }

    [Fact]
    public async Task TheSelectionFollowsItsSessionAndNotItsRow()
    {
        await _tab.LoadAsync();
        _tab.Select(1);

        _server.Lists.Enqueue([Report with { Query = "SELECT next", Seconds = 1 }, Backup]);
        await _tab.TickAsync();

        Assert.Equal(0, _tab.SelectedRow);
        Assert.Equal("SELECT next", _tab.Selected?.Query);
    }

    [Fact]
    public async Task ASessionUnderAReusedIdIsNotTheOnePicked()
    {
        await _tab.LoadAsync();
        _tab.Select(1);

        _server.Lists.Enqueue([Report with { SessionKey = "later" }]);
        await _tab.TickAsync();

        Assert.Null(_tab.Selected);
        Assert.False(_tab.CanAct(ProcessAction.Terminate));
    }

    [Fact]
    public async Task AnActionIsOfferedOnlyWhereTheSessionTakesIt()
    {
        await _tab.LoadAsync();

        _tab.Select(2);
        Assert.False(_tab.CanAct(ProcessAction.Cancel));
        Assert.True(_tab.CanAct(ProcessAction.Terminate));

        _tab.Select(1);
        Assert.True(_tab.CanAct(ProcessAction.Cancel));
    }

    [Fact]
    public async Task AReadOnlyConnectionListsAndOffersNothing()
    {
        _session.IsReadOnly = true;
        await _tab.LoadAsync();
        _tab.Select(1);

        Assert.NotNull(_tab.Selected);
        Assert.False(_tab.CanAct(ProcessAction.Cancel));
        Assert.False(_tab.CanAct(ProcessAction.Terminate));
    }

    [Fact]
    public async Task ADeclinedQuestionRunsNothing()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _view.Answer = false;

        await _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);

        var plan = Assert.Single(_server.Plans);
        Assert.Equal((0, true), (plan.Runs, plan.Disposed));
        Assert.Equal("ask Terminate 7 END 7", _view.Shown[^1]);
        Assert.True(_tab.CanAct(ProcessAction.Terminate));
    }

    [Fact]
    public async Task AnEndedSessionIsReadUntilTheServerLetsItGo()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.Lists.Enqueue([Backup, Report, Idle]);
        _server.Lists.Enqueue([Backup, Idle]);

        await _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);

        Assert.Equal<string>(
            ["ask Terminate 7 END 7", "ending 7", "list 30 7 8", "list 30 8", "outcome Terminate 7 Done"],
            _view.Shown.Skip(2));
        Assert.True(Assert.Single(_server.Plans).Confirmed);
        Assert.Null(_tab.Selected);
    }

    [Fact]
    public async Task ASessionSlowToEndIsNotSaidToBeOverNorReadForever()
    {
        await _tab.LoadAsync();
        _tab.Select(1);

        await _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);

        Assert.Equal(5, _server.Reads);
        Assert.Contains("ending 7", _view.Shown);
        Assert.DoesNotContain("outcome Terminate 7 Done", _view.Shown);
        Assert.False(_tab.IsRunning);

        _server.Lists.Enqueue([Backup, Idle]);
        await _tab.TickAsync();
        Assert.Equal("outcome Terminate 7 Done", _view.Shown[^1]);
        await _tab.TickAsync();
        Assert.Single(_view.Shown, "outcome Terminate 7 Done");
    }

    [Fact]
    public async Task AnActionSafeModeLetsRunAsksNothing()
    {
        _server.Gate = SaveGate.Run;
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.Lists.Enqueue([Backup, Stopped, Idle]);

        await _tab.ActAsync(ProcessAction.Cancel, _tab.Selected!);

        Assert.Equal<string>(["outcome Cancel 7 Done", "list 30 7 8"], _view.Shown.Skip(2));
        Assert.False(Assert.Single(_server.Plans).Confirmed);
    }

    [Fact]
    public async Task ACancelledStatementIsReadUntilItStops()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.Lists.Enqueue([Backup, Report, Idle]);
        _server.Lists.Enqueue([Backup, Stopped, Idle]);

        await _tab.ActAsync(ProcessAction.Cancel, _tab.Selected!);

        Assert.Equal(3, _server.Reads);
        Assert.False(_tab.CanAct(ProcessAction.Cancel));
        Assert.True(_tab.CanAct(ProcessAction.Terminate));
    }

    [Fact]
    public async Task AStatementSlowToStopIsNotReadForever()
    {
        await _tab.LoadAsync();
        _tab.Select(1);

        await _tab.ActAsync(ProcessAction.Cancel, _tab.Selected!);

        Assert.Equal(5, _server.Reads);
        Assert.True(_tab.CanAct(ProcessAction.Cancel));
        Assert.False(_tab.IsRunning);
    }

    [Fact]
    public async Task TheNextStatementOfACancelledSessionEndsTheReads()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.Lists.Enqueue([Backup, Report with { StatementKey = "the next one" }, Idle]);

        await _tab.ActAsync(ProcessAction.Cancel, _tab.Selected!);

        Assert.Equal(2, _server.Reads);
    }

    [Fact]
    public async Task ARefusedActionSaysSoAndKeepsTheList()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.Outcome = new ProcessOutcome.Failed(Error("driver.server", "permission denied"));

        await _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);

        Assert.Equal("outcome Terminate 7 Failed", _view.Shown[^1]);
        Assert.Equal(1, _server.Reads);
        Assert.Equal("7", _tab.Selected?.Id);
    }

    [Fact]
    public async Task AnActionTheCoreRefusesToSendReadsAsFailed()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.Refusal = Error("admin.safe_mode_changed", "changed");

        await _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);

        Assert.Equal("outcome Terminate 7 Failed", _view.Shown[^1]);
    }

    [Fact]
    public async Task ATimedReadShowsNothingUntilItLandsAndWaitsForNoOther()
    {
        await _tab.LoadAsync();
        var reading = new Gate();
        _server.Reading = reading;

        var ticking = _tab.TickAsync();
        await reading.Reached;
        Assert.False(_tab.IsRunning);
        await _tab.TickAsync();
        reading.Open();
        await ticking;

        Assert.Equal(2, _server.Reads);
        Assert.Equal<string>(["list 30 7 8"], _view.Shown.Skip(2));
    }

    [Fact]
    public async Task AReadUnderWayBeforeTheActionConfirmsNoEnd()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        var process = _tab.Selected!;
        var reading = new Gate();
        _server.Reading = reading;
        var ticking = _tab.TickAsync();
        await reading.Reached;
        _server.Reading = null;
        _server.Lists.Enqueue([Backup, Idle]);
        _server.Lists.Enqueue([Backup, Report, Idle]);
        _server.Lists.Enqueue([Backup, Idle]);

        var acting = _tab.ActAsync(ProcessAction.Terminate, process);
        reading.Open();
        await ticking;
        await acting;

        Assert.Equal<string>(
            ["ask Terminate 7 END 7", "ending 7", "list 30 8", "list 30 7 8", "list 30 8", "outcome Terminate 7 Done"],
            _view.Shown.Skip(2));
    }

    [Fact]
    public async Task AnEndNoListConfirmsIsNotSaidToBeOver()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.ReadFailure = Error("driver.connection_lost", "gone");

        await _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);

        Assert.Equal<string>(["ending 7", "failed driver.connection_lost automatic"], _view.Shown.Skip(3));
    }

    // Another login can cancel the read on the server, and the exception then comes with no token of this tab's fired.
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task AReadTheServerCancelledStopsAndThrowsNothing(bool automatic)
    {
        await _tab.LoadAsync();
        _server.CancelsReads = true;

        await (automatic ? _tab.TickAsync() : _tab.LoadAsync());

        Assert.Equal("stopped", _view.Shown[^1]);
        Assert.Equal(3, _tab.Rows.Count);
        Assert.False(_tab.IsRunning);
    }

    [Fact]
    public async Task AnActionTheServerCancelledBeforeItWasSentThrowsNothing()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        _server.CancelsRuns = true;

        await _tab.ActAsync(ProcessAction.Cancel, _tab.Selected!);

        Assert.Equal("stopped", _view.Shown[^1]);
        Assert.True(_tab.CanAct(ProcessAction.Cancel));
    }

    // The window writes its session to disk on StateChanged.
    [Fact]
    public async Task ATimedReadAndAPickTellTheWindowNothing()
    {
        await _tab.LoadAsync();
        var (state, commands) = (0, 0);
        _tab.StateChanged += (_, _) => state++;
        _tab.CommandsChanged += (_, _) => commands++;

        await _tab.TickAsync();
        _tab.Select(1);

        Assert.Equal((0, 2), (state, commands));
        await _tab.LoadAsync();
        Assert.Equal(2, state);
    }

    [Fact]
    public async Task AnActionIsPlannedOnTheSessionAsItWasSeen()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        var seen = _tab.Selected!;
        _server.Lists.Enqueue([Report with { StatementKey = "next", Query = "SELECT next" }]);
        await _tab.TickAsync();

        await _tab.ActAsync(ProcessAction.Cancel, seen);

        Assert.Equal("SELECT next", _tab.Selected?.Query);
        Assert.Equal(seen, Assert.Single(_server.Plans).Process);
    }

    [Fact]
    public async Task AFailedReadKeepsTheRows()
    {
        await _tab.LoadAsync();
        _server.ReadFailure = Error("driver.timeout", "late");

        await _tab.TickAsync();

        Assert.Equal("failed driver.timeout automatic", _view.Shown[^1]);
        Assert.Equal(3, _tab.Rows.Count);
    }

    [Fact]
    public async Task StopEndsTheReadAndTheTabCanReadAgain()
    {
        var reading = new Gate();
        _server.Reading = reading;

        var loading = _tab.LoadAsync();
        await reading.Reached;
        Assert.True(_tab.IsRunning);
        _tab.Stop();
        await loading;

        Assert.Equal<string>(["reading", "stopped"], _view.Shown);
        _server.Reading = null;
        await _tab.LoadAsync();
        Assert.Equal("list 30 7 8", _view.Shown[^1]);
    }

    [Fact]
    public async Task ClosingEndsTheQuestionAndLetsTheSessionGoOnce()
    {
        await _tab.LoadAsync();
        _tab.Select(1);
        var asking = new Gate();
        _view.Asking = asking;

        var acting = _tab.ActAsync(ProcessAction.Terminate, _tab.Selected!);
        await asking.Reached;
        await Task.WhenAll(_tab.CloseAsync(), _tab.CloseAsync());
        await acting;

        Assert.Equal(0, Assert.Single(_server.Plans).Runs);
        Assert.Equal(1, _session.Releases);
        await _tab.LoadAsync();
        Assert.Equal(1, _server.Reads);
    }

    private static CoreError Error(string code, string message) => new(code, [code], message, null, null);

    private static ServerProcessInfo Process(
        string id,
        string key,
        string query,
        long seconds,
        string? user = "app",
        ProcessActivity activity = ProcessActivity.Running) =>
        new(
            id,
            key,
            "statement of " + key,
            user,
            null,
            null,
            null,
            null,
            null,
            null,
            seconds,
            query,
            activity,
            activity == ProcessActivity.Idle
                ? [ProcessAction.Terminate]
                : [ProcessAction.Cancel, ProcessAction.Terminate]);

    private sealed class FakeServer : IServerProcesses
    {
        private IReadOnlyList<ServerProcessInfo> _last = [];

        // The last one answers every read after it.
        public Queue<IReadOnlyList<ServerProcessInfo>> Lists { get; } = [];

        public Gate? Reading { get; set; }

        public CoreError? ReadFailure { get; set; }

        public bool CancelsReads { get; set; }

        public bool CancelsRuns { get; set; }

        public CoreError? Refusal { get; set; }

        public SaveGate Gate { get; set; } = SaveGate.Confirm;

        public ProcessOutcome Outcome { get; set; } = new ProcessOutcome.Done();

        public int Reads { get; private set; }

        public IReadOnlyList<ProcessColumn> Columns { get; set; } =
        [
            ProcessColumn.Id,
            ProcessColumn.User,
            ProcessColumn.Database,
            ProcessColumn.Seconds,
            ProcessColumn.Query,
        ];

        public List<FakePlan> Plans { get; } = [];

        public async Task<ServerProcessList> ListAsync(CancellationToken cancellationToken)
        {
            Reads++;
            if (Reading is { } reading)
            {
                await reading.PassAsync(cancellationToken);
            }

            if (CancelsReads)
            {
                throw new OperationCanceledException();
            }

            if (ReadFailure is { } failure)
            {
                throw new TableProException(failure);
            }

            if (Lists.TryDequeue(out var next))
            {
                _last = next;
            }

            return new ServerProcessList(Columns, _last);
        }

        public IProcessPlan Plan(ProcessAction action, ServerProcessInfo process)
        {
            var plan = new FakePlan(this, process);
            Plans.Add(plan);
            return plan;
        }
    }

    private sealed class FakePlan(FakeServer server, ServerProcessInfo process) : IProcessPlan
    {
        public ServerProcessInfo Process => process;

        public string Statement => $"END {process.Id}";

        public SaveGate Gate => server.Gate;

        public int Runs { get; private set; }

        public bool Confirmed { get; private set; }

        public bool Disposed { get; private set; }

        public Task<ProcessOutcome> RunAsync(bool confirmed, CancellationToken cancellationToken)
        {
            Runs++;
            Confirmed = confirmed;
            if (server.CancelsRuns)
            {
                throw new OperationCanceledException();
            }

            return server.Refusal is { } refusal
                ? Task.FromException<ProcessOutcome>(new TableProException(refusal))
                : Task.FromResult(server.Outcome);
        }

        public void Dispose() => Disposed = true;
    }

    private sealed class FakeView : IProcessesTabView
    {
        public ProcessesTab? Tab { get; set; }

        public List<string> Shown { get; } = [];

        public bool Answer { get; set; } = true;

        public Gate? Asking { get; set; }

        public void ShowReading() => Shown.Add("reading");

        public void ShowList(bool automatic) =>
            Shown.Add("list " + string.Join(' ', (Tab?.Rows ?? []).Select(row => row.Id)));

        public void ShowFailure(CoreError failure, bool automatic) =>
            Shown.Add($"failed {failure.Code}{(automatic ? " automatic" : string.Empty)}");

        public void ShowStopped() => Shown.Add("stopped");

        public async Task<bool> ConfirmAsync(
            ProcessAction action,
            ServerProcessInfo process,
            string statement,
            CancellationToken cancellationToken)
        {
            Shown.Add($"ask {action} {process.Id} {statement}");
            if (Asking is { } asking)
            {
                await asking.PassAsync(cancellationToken);
            }

            return Answer;
        }

        public void ShowOutcome(ProcessAction action, ServerProcessInfo process, ProcessOutcome outcome) =>
            Shown.Add($"outcome {action} {process.Id} {outcome.GetType().Name}");

        public void ShowEnding(ServerProcessInfo process) => Shown.Add($"ending {process.Id}");
    }
}
