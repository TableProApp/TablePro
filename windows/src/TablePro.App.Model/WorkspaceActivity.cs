namespace TablePro.App.Model;

// One export, import or catalog change at a time in a window.
public sealed class WorkspaceActivity
{
    private ActivityRun? _running;

    public event EventHandler? Changed;

    public bool IsBusy => _running is not null;

    // Null while another one runs. The caller disposes it as the work ends, which lets the next one start.
    public ActivityRun? TryBegin()
    {
        if (_running is not null)
        {
            return null;
        }

        var run = new ActivityRun(this);
        _running = run;
        Changed?.Invoke(this, EventArgs.Empty);
        return run;
    }

    public void Cancel() => _running?.Cancel();

    internal void End(ActivityRun run)
    {
        if (ReferenceEquals(_running, run))
        {
            _running = null;
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }
}

public sealed class ActivityRun : IDisposable
{
    private readonly WorkspaceActivity _owner;
    private readonly CancellationTokenSource _source = new();
    private bool _ended;

    internal ActivityRun(WorkspaceActivity owner)
    {
        _owner = owner;
        Token = _source.Token;
    }

    public CancellationToken Token { get; }

    public void Dispose()
    {
        if (_ended)
        {
            return;
        }

        _ended = true;
        _source.Dispose();
        _owner.End(this);
    }

    internal void Cancel() => _source.Cancel();
}
