using TablePro.Interop;

namespace TablePro.App.Model;

public interface ICompareTabView
{
    void ShowReading();

    void ShowComparison(SchemaComparison comparison);

    void ShowStopped();

    void ShowFailure(CoreError failure);

    // The source's connection closed before it was read.
    void ShowSourceClosed();
}

// The tables of another open connection against this one's. It only reads: the script opens in an editor tab.
public sealed class CompareTab : IWorkspaceTab
{
    private readonly ITabSession _session;
    private readonly ICompareTabView _view;
    private readonly TabWork _work = new();
    private CancellationTokenSource? _reading;
    private int _reads;
    private Task? _closing;

    public CompareTab(ITabSession session, ICompareTabView view, string title)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(title);
        _session = session;
        _view = view;
        Title = title;
    }

    public event EventHandler? StateChanged;

    public string Title { get; }

    public TabKind Kind => TabKind.Compare;

    public bool IsRunning { get; private set; }

    // The reads run on the sessions' pooled connections, which hold no transaction.
    public TransactionState Transaction => TransactionState.Idle;

    public bool HasUnsavedChanges => false;

    public SchemaComparison? Comparison { get; private set; }

    public Task<bool> ConfirmCloseAsync(bool offerSave) => Task.FromResult(true);

    public SessionTab Snapshot() => new() { Kind = TabKind.Compare, Title = Title };

    public SessionTab WithPendingWork(SessionTab snapshot) => snapshot;

    // A compare still running gives way to the new one.
    public async Task CompareAsync(Func<CancellationToken, Task<SchemaComparison>> compare)
    {
        ArgumentNullException.ThrowIfNull(compare);
        if (_work.IsClosed)
        {
            return;
        }

        Forget();
        using var reading = new CancellationTokenSource();
        _reading = reading;
        var read = _reads;
        try
        {
            await _work.RunAsync(token => ReadAsync(compare, read, reading.Token, token)).ConfigureAwait(true);
        }
        finally
        {
            if (ReferenceEquals(_reading, reading))
            {
                _reading = null;
            }
        }
    }

    // The choices it was made from changed, so its script is no longer about what the tab shows.
    public void Forget()
    {
        _reads++;
        _reading?.Cancel();
        Comparison = null;
        SetRunning(false);
    }

    public void Stop() => _reading?.Cancel();

    public Task CloseAsync() => _closing ??= CloseOnceAsync();

    private async Task CloseOnceAsync()
    {
        await _work.CloseAsync().ConfigureAwait(true);
        await _session.ReleaseAsync().ConfigureAwait(true);
    }

    private async Task ReadAsync(
        Func<CancellationToken, Task<SchemaComparison>> compare,
        int read,
        CancellationToken stop,
        CancellationToken closing)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(stop, closing);
        SetRunning(true);
        _view.ShowReading();
        try
        {
            var comparison = await compare(linked.Token).ConfigureAwait(true);
            if (IsCurrent(read))
            {
                Comparison = comparison;
                SetRunning(false);
                _view.ShowComparison(comparison);
            }
        }
        catch (OperationCanceledException) when (!_work.IsClosed)
        {
            if (IsCurrent(read))
            {
                SetRunning(false);
                _view.ShowStopped();
            }
        }
        catch (ObjectDisposedException)
        {
            if (IsCurrent(read))
            {
                SetRunning(false);
                _view.ShowSourceClosed();
            }
        }
        catch (TableProException exception)
        {
            if (IsCurrent(read))
            {
                SetRunning(false);
                _view.ShowFailure(exception.Error);
            }
        }
    }

    private bool IsCurrent(int read) => read == _reads && !_work.IsClosed;

    private void SetRunning(bool running)
    {
        if (IsRunning != running)
        {
            IsRunning = running;
            StateChanged?.Invoke(this, EventArgs.Empty);
        }
    }
}
