namespace TablePro.App.Model;

// A run with nothing on screen yet, which shows that it is still going once it has lasted a second.
public sealed class RunWait(TimeProvider clock)
{
    public static readonly TimeSpan Delay = TimeSpan.FromSeconds(1);

    private Run? _run;

    // A run began or ended; when Left runs out is for the view's own timer.
    public event EventHandler? Changed;

    public bool Shows => Left == TimeSpan.Zero;

    // Until it shows; null while no run waits.
    public TimeSpan? Left
    {
        get
        {
            if (_run is not { } run)
            {
                return null;
            }

            var left = Delay - clock.GetElapsedTime(run.Started);
            return left > TimeSpan.Zero ? left : TimeSpan.Zero;
        }
    }

    // Disposed however the run ends, a throw included; it ends only its own wait, not a later run's.
    public IDisposable Begin()
    {
        var run = new Run(this, clock.GetTimestamp());
        _run = run;
        Changed?.Invoke(this, EventArgs.Empty);
        return run;
    }

    // Its results are on screen, or the view was cleared.
    public void End()
    {
        if (_run is null)
        {
            return;
        }

        _run = null;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private sealed class Run(RunWait wait, long started) : IDisposable
    {
        public long Started => started;

        public void Dispose()
        {
            if (ReferenceEquals(wait._run, this))
            {
                wait.End();
            }
        }
    }
}
