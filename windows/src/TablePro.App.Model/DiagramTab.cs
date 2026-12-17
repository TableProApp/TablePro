using TablePro.Interop;

namespace TablePro.App.Model;

// What a diagram tab shows while it reads, once it has read, and when a read ends without a diagram.
public interface IDiagramTabView
{
    // A diagram on screen stays there until the new one arrives.
    void ShowReading(DiagramReadProgress progress);

    void ShowDiagram(SchemaDiagram diagram);

    void ShowStopped();

    void ShowFailure(CoreError failure);
}

// A schema's ER diagram: its tables and their foreign keys, read in the core two tables at a time with Stop.
public sealed class DiagramTab : IWorkspaceTab
{
    private readonly ITabSession _session;
    private readonly IDiagramTabView _view;
    private readonly TabWork _work = new();
    private CancellationTokenSource? _reading;
    private int _reads;
    private Task? _closing;

    public DiagramTab(ITabSession session, IDiagramTabView view, string? schema, string title)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(title);
        _session = session;
        _view = view;
        Schema = schema;
        Title = title;
    }

    public event EventHandler? StateChanged;

    // Null: the connection's default schema, as an engine without schemas names its own.
    public string? Schema { get; }

    public string Title { get; }

    public TabKind Kind => TabKind.Diagram;

    public bool IsRunning { get; private set; }

    // The reads run on the session's pooled connections, which hold no transaction.
    public TransactionState Transaction => TransactionState.Idle;

    public bool HasUnsavedChanges => false;

    // The diagram on screen: null until the first read ends with one.
    public SchemaDiagram? Diagram { get; private set; }

    // Where the user put the tables, for a reopened tab; the view keeps them up to date.
    public IReadOnlyDictionary<string, DiagramPoint>? Places { get; set; }

    public Task<bool> ConfirmCloseAsync(bool offerSave) => Task.FromResult(true);

    public SessionTab Snapshot() => new()
    {
        Kind = TabKind.Diagram,
        Title = Title,
        Schema = Schema,
        DiagramPlaces = Places is { Count: > 0 } places ? places : null,
    };

    // A diagram is read again from the server, so nothing of it waits to be saved.
    public SessionTab WithPendingWork(SessionTab snapshot) => snapshot;

    // Also Refresh, which replaces a read still running; the diagram on screen stays until the new one arrives.
    public async Task LoadAsync()
    {
        if (_work.IsClosed)
        {
            return;
        }

        _reading?.Cancel();
        using var reading = new CancellationTokenSource();
        _reading = reading;
        var read = ++_reads;
        try
        {
            await _work.RunAsync(token => ReadAsync(read, reading.Token, token)).ConfigureAwait(true);
        }
        finally
        {
            if (ReferenceEquals(_reading, reading))
            {
                _reading = null;
            }
        }
    }

    // The diagram on screen stays; with none, the view says the read stopped.
    public void Stop() => _reading?.Cancel();

    public Task CloseAsync() => _closing ??= CloseOnceAsync();

    // The read in flight stops and ends before the session it uses is let go.
    private async Task CloseOnceAsync()
    {
        await _work.CloseAsync().ConfigureAwait(true);
        Diagram?.Dispose();
        Diagram = null;
        await _session.ReleaseAsync().ConfigureAwait(true);
    }

    private async Task ReadAsync(int read, CancellationToken stop, CancellationToken closing)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(stop, closing);
        SetRunning(true);
        _view.ShowReading(new DiagramReadProgress(0, 0));
        // A count posted before the read ended arrives after it, and is not shown then.
        var progress = new Progress<DiagramReadProgress>(reported =>
        {
            if (read == _reads && IsRunning && !_work.IsClosed)
            {
                _view.ShowReading(reported);
            }
        });
        try
        {
            var diagram = await _session.ReadDiagramAsync(Schema, progress, linked.Token).ConfigureAwait(true);
            if (_work.IsClosed || read != _reads)
            {
                diagram.Dispose();
                return;
            }

            var shown = Diagram;
            Diagram = diagram;
            SetRunning(false);
            _view.ShowDiagram(diagram);
            shown?.Dispose();
        }
        catch (OperationCanceledException) when (!_work.IsClosed)
        {
            if (read == _reads)
            {
                SetRunning(false);
                _view.ShowStopped();
            }
        }
        catch (TableProException exception)
        {
            if (read == _reads && !_work.IsClosed)
            {
                SetRunning(false);
                _view.ShowFailure(exception.Error);
            }
        }
        finally
        {
            if (read == _reads && IsRunning)
            {
                SetRunning(false);
            }
        }
    }

    private void SetRunning(bool running)
    {
        IsRunning = running;
        StateChanged?.Invoke(this, EventArgs.Empty);
    }
}
