using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model;

public interface IProcessesTabView
{
    // Not called for a read on the timer, which shows nothing until it lands.
    void ShowReading();

    // Rows, Columns and Selected changed. Automatic leaves what was said about an action in place.
    void ShowList(bool automatic);

    // The rows shown stay, and so does what was said about an action.
    void ShowFailure(CoreError failure, bool automatic);

    void ShowStopped();

    // The token takes the question away with the tab.
    Task<bool> ConfirmAsync(
        ProcessAction action,
        ServerProcessInfo process,
        string statement,
        CancellationToken cancellationToken);

    void ShowOutcome(ProcessAction action, ServerProcessInfo process, ProcessOutcome outcome);

    // The server took the order to end the session, and no list without it has come back yet.
    void ShowEnding(ServerProcessInfo process);
}

public interface IProcessPlan : IDisposable
{
    string Statement { get; }

    SaveGate Gate { get; }

    Task<ProcessOutcome> RunAsync(bool confirmed, CancellationToken cancellationToken);
}

public interface IServerProcesses
{
    Task<ServerProcessList> ListAsync(CancellationToken cancellationToken);

    IProcessPlan Plan(ProcessAction action, ServerProcessInfo process);
}

public sealed class CoreServerProcesses(DatabaseSession session) : IServerProcesses
{
    public Task<ServerProcessList> ListAsync(CancellationToken cancellationToken) =>
        session.ServerProcessesAsync(cancellationToken);

    public IProcessPlan Plan(ProcessAction action, ServerProcessInfo process) =>
        new CorePlan(session.PlanProcessAction(action, process));

    private sealed class CorePlan(ProcessActionPlan plan) : IProcessPlan
    {
        public string Statement => plan.Statement;

        public SaveGate Gate => plan.Gate;

        public Task<ProcessOutcome> RunAsync(bool confirmed, CancellationToken cancellationToken) =>
            plan.RunAsync(confirmed, cancellationToken);

        public void Dispose() => plan.Dispose();
    }
}

public readonly record struct ProcessOrder(ProcessColumn Column, bool Ascending);

// The server's sessions, read again on a timer, with the action on the one picked (docs/decisions/0051).
public sealed class ProcessesTab : IWorkspaceTab
{
    // A server acts a moment after it answers, so the list is read a few times until it shows that, then on the timer.
    private const int EndingReads = 4;

    private readonly ITabSession _session;
    private readonly IProcessesTabView _view;
    private readonly IServerProcesses _server;
    private readonly TimeSpan _endingPause;
    private readonly TabWork _work = new();
    private IReadOnlyList<ServerProcessInfo> _listed = [];
    private CancellationTokenSource? _stop;
    private Task<bool>? _reading;
    private bool _acting;
    private ServerProcessInfo? _ending;
    private Task? _closing;

    public ProcessesTab(
        ITabSession session,
        IProcessesTabView view,
        IServerProcesses server,
        string title,
        TimeSpan? endingPause = null)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(title);
        _session = session;
        _view = view;
        _server = server;
        _endingPause = endingPause ?? TimeSpan.FromMilliseconds(400);
        Title = title;
    }

    // IsRunning changed. The window saves its session on this one, so a read on the timer never raises it.
    public event EventHandler? StateChanged;

    // Selected or what CanAct answers changed.
    public event EventHandler? CommandsChanged;

    public string Title { get; }

    public TabKind Kind => TabKind.Processes;

    // What Stop can end: a read on the timer is left out, or the tab would show its ring every few seconds.
    public bool IsRunning => _stop is not null;

    public TransactionState Transaction => TransactionState.Idle;

    public bool HasUnsavedChanges => false;

    public bool IsReadOnly => _session.IsReadOnly;

    public IReadOnlyList<ProcessColumn> Columns { get; private set; } = [];

    // In Order, or as the server gave them: the longest in its state first.
    public IReadOnlyList<ServerProcessInfo> Rows { get; private set; } = [];

    public ProcessOrder? Order { get; private set; }

    // The session picked, which a new list finds again; null once it is gone, so no action moves to another row.
    public ServerProcessInfo? Selected { get; private set; }

    public int SelectedRow => Selected is { } selected ? IndexOf(Rows, selected) : -1;

    public Task<bool> ConfirmCloseAsync(bool offerSave) => Task.FromResult(true);

    public SessionTab WithPendingWork(SessionTab snapshot) => snapshot;

    public SessionTab Snapshot() => new() { Kind = TabKind.Processes, Title = Title };

    public bool CanAct(ProcessAction action) => Selected is { } selected && CanAct(action, selected);

    public void Select(int row) => SetSelected(row >= 0 && row < Rows.Count ? Rows[row] : null);

    public void Sort(ProcessOrder? order)
    {
        Order = order;
        Rows = InOrder(_listed);
    }

    public Task LoadAsync() => _acting ? Task.CompletedTask : ReadAsync(automatic: false);

    // On the timer: skipped while a read or an action is under way, whose own read is the newer one.
    public Task TickAsync() => _reading is null && !_acting ? ReadAsync(automatic: true) : Task.CompletedTask;

    public void Stop() => _stop?.Cancel();

    // On the session as the person saw it: a refresh since then can have put its next statement in Selected.
    public async Task ActAsync(ProcessAction action, ServerProcessInfo process)
    {
        ArgumentNullException.ThrowIfNull(process);
        if (CanAct(action, process))
        {
            await _work.RunAsync(cancellationToken => ActOnAsync(action, process, cancellationToken)).ConfigureAwait(true);
        }
    }

    public Task CloseAsync() => _closing ??= CloseOnceAsync();

    // What the grid shows; a value the server hides or the session lacks is blank, not NULL.
    public IReadOnlyList<string?> Cells(ServerProcessInfo process)
    {
        ArgumentNullException.ThrowIfNull(process);
        return [.. Columns.Select(column => CellText(process, column))];
    }

    public static string DurationText(long seconds)
    {
        var (minutes, rest) = Math.DivRem(Math.Max(0, seconds), 60);
        var (hours, left) = Math.DivRem(minutes, 60);
        return hours == 0
            ? string.Create(CultureInfo.InvariantCulture, $"{left}:{rest:00}")
            : string.Create(CultureInfo.InvariantCulture, $"{hours}:{left:00}:{rest:00}");
    }

    private static string CellText(ServerProcessInfo process, ProcessColumn column) => column switch
    {
        ProcessColumn.Id => process.Id,
        ProcessColumn.OpenTransactions => process.OpenTransactions?.ToString(CultureInfo.InvariantCulture) ?? string.Empty,
        ProcessColumn.Seconds => process.Seconds is { } seconds ? DurationText(seconds) : string.Empty,
        _ => TextOf(process, column) ?? string.Empty,
    };

    private static string? TextOf(ServerProcessInfo process, ProcessColumn column) => column switch
    {
        ProcessColumn.User => process.User,
        ProcessColumn.Database => process.Database,
        ProcessColumn.Client => process.Client,
        ProcessColumn.Application => process.Application,
        ProcessColumn.Command => process.Command,
        ProcessColumn.State => process.State,
        ProcessColumn.Query => process.Query,
        _ => null,
    };

    private bool CanAct(ProcessAction action, ServerProcessInfo process) =>
        !_acting && !IsRunning && !_work.IsClosed && !IsReadOnly && process.Actions.Contains(action);

    private static int IndexOf(IReadOnlyList<ServerProcessInfo> rows, ServerProcessInfo process)
    {
        for (var row = 0; row < rows.Count; row++)
        {
            if (rows[row].IsSameSession(process))
            {
                return row;
            }
        }

        return -1;
    }

    private async Task CloseOnceAsync()
    {
        await _work.CloseAsync().ConfigureAwait(true);
        await _session.ReleaseAsync().ConfigureAwait(true);
    }

    private async Task ReadAsync(bool automatic)
    {
        if (_work.IsClosed)
        {
            return;
        }

        _reading ??= _work.RunAsync(cancellationToken => ReadListAsync(automatic, cancellationToken));
        var reading = _reading;
        try
        {
            await reading.ConfigureAwait(true);
        }
        finally
        {
            if (ReferenceEquals(_reading, reading))
            {
                _reading = null;
            }
        }
    }

    private async Task ReadListAsync(bool automatic, CancellationToken cancellationToken)
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        if (!automatic)
        {
            SetStop(stop);
            _view.ShowReading();
        }

        try
        {
            Take(await _server.ListAsync(stop.Token).ConfigureAwait(true), automatic);
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                _view.ShowFailure(exception.Error, automatic);
            }
        }
        catch (OperationCanceledException) when (!_work.IsClosed)
        {
            // Stop, or another login that cancelled this very read on the server.
            _view.ShowStopped();
        }
        finally
        {
            if (!automatic)
            {
                SetStop(null);
            }
        }
    }

    private void Take(ServerProcessList list, bool automatic)
    {
        if (_work.IsClosed)
        {
            return;
        }

        _listed = list.Processes;
        Columns = list.Columns;
        Rows = InOrder(_listed);
        var row = Selected is { } selected ? IndexOf(Rows, selected) : -1;
        Selected = row < 0 ? null : Rows[row];
        _view.ShowList(automatic);
        // Said to be over only once a list comes back without it: a long transaction takes time to roll back.
        if (_ending is { } ending && IndexOf(Rows, ending) < 0)
        {
            _ending = null;
            _view.ShowOutcome(ProcessAction.Terminate, ending, new ProcessOutcome.Done());
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private async Task ActOnAsync(ProcessAction action, ServerProcessInfo process, CancellationToken cancellationToken)
    {
        _acting = true;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        try
        {
            if (await RunPlanAsync(action, process, stop, cancellationToken).ConfigureAwait(true) is not { } outcome
                || _work.IsClosed)
            {
                return;
            }

            _ending = null;
            var ending = action == ProcessAction.Terminate && outcome is ProcessOutcome.Done ? process : null;
            if (ending is null)
            {
                _view.ShowOutcome(action, process, outcome);
            }
            else
            {
                _view.ShowEnding(process);
            }

            if (outcome is not ProcessOutcome.Failed)
            {
                var cancelled = action == ProcessAction.Cancel && outcome is ProcessOutcome.Done ? process : null;
                await ReadAfterAsync(ending, cancelled, stop.Token).ConfigureAwait(true);
            }
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                _view.ShowFailure(exception.Error, automatic: true);
            }
        }
        catch (OperationCanceledException) when (!_work.IsClosed)
        {
            _view.ShowStopped();
        }
        finally
        {
            _acting = false;
            SetStop(null);
        }
    }

    // Null when the question was declined.
    private async Task<ProcessOutcome?> RunPlanAsync(
        ProcessAction action,
        ServerProcessInfo process,
        CancellationTokenSource stop,
        CancellationToken closing)
    {
        try
        {
            using var plan = _server.Plan(action, process);
            var asks = plan.Gate == SaveGate.Confirm;
            if (asks && !await _view.ConfirmAsync(action, process, plan.Statement, closing).ConfigureAwait(true))
            {
                return null;
            }

            closing.ThrowIfCancellationRequested();
            SetStop(stop);
            return await plan.RunAsync(confirmed: asks, stop.Token).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            return new ProcessOutcome.Failed(exception.Error);
        }
    }

    // A read already under way began before the action, so its list says nothing about it.
    private async Task ReadAfterAsync(
        ServerProcessInfo? ending,
        ServerProcessInfo? cancelled,
        CancellationToken cancellationToken)
    {
        while (_reading is { } earlier)
        {
            await earlier.ConfigureAwait(true);
            if (ReferenceEquals(_reading, earlier))
            {
                _reading = null;
            }
        }

        _ending = ending;
        Take(await _server.ListAsync(cancellationToken).ConfigureAwait(true), automatic: true);
        for (var read = 1; read < EndingReads && (_ending is not null || StillRuns(cancelled)); read++)
        {
            await Task.Delay(_endingPause, cancellationToken).ConfigureAwait(true);
            Take(await _server.ListAsync(cancellationToken).ConfigureAwait(true), automatic: true);
        }
    }

    private bool StillRuns(ServerProcessInfo? cancelled) =>
        cancelled is not null && _listed.Any(process => process.IsSameSession(cancelled)
            && string.Equals(process.StatementKey, cancelled.StatementKey, StringComparison.Ordinal)
            && process.Actions.Contains(ProcessAction.Cancel));

    private IReadOnlyList<ServerProcessInfo> InOrder(IReadOnlyList<ServerProcessInfo> listed)
    {
        if (Order is not { } order)
        {
            return listed;
        }

        Comparison<ServerProcessInfo> compare = order.Column switch
        {
            ProcessColumn.Id => CompareProcessId,
            ProcessColumn.OpenTransactions => (left, right) => Nullable.Compare(left.OpenTransactions, right.OpenTransactions),
            ProcessColumn.Seconds => (left, right) => Nullable.Compare(left.Seconds, right.Seconds),
            _ => (left, right) => StringComparer.CurrentCultureIgnoreCase.Compare(
                TextOf(left, order.Column), TextOf(right, order.Column)),
        };
        var comparer = Comparer<ServerProcessInfo>.Create(compare);
        return order.Ascending
            ? [.. listed.OrderBy(process => process, comparer)]
            : [.. listed.OrderByDescending(process => process, comparer)];
    }

    private static int CompareProcessId(ServerProcessInfo left, ServerProcessInfo right)
    {
        var leftIsNumber = long.TryParse(left.Id, NumberStyles.Integer, CultureInfo.InvariantCulture, out var leftNumber);
        var rightIsNumber = long.TryParse(right.Id, NumberStyles.Integer, CultureInfo.InvariantCulture, out var rightNumber);
        return (leftIsNumber, rightIsNumber) switch
        {
            (true, true) => leftNumber.CompareTo(rightNumber),
            (true, false) => -1,
            (false, true) => 1,
            (false, false) => StringComparer.Ordinal.Compare(left.Id, right.Id),
        };
    }

    private void SetSelected(ServerProcessInfo? process)
    {
        Selected = process;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private void SetStop(CancellationTokenSource? stop)
    {
        var wasRunning = IsRunning;
        _stop = stop;
        if (wasRunning != IsRunning)
        {
            StateChanged?.Invoke(this, EventArgs.Empty);
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }
}
