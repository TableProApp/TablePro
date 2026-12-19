using System.Diagnostics;

namespace TablePro.Interop.Tests;

// Windows cannot reset the process's lifetime peak working set, so the peak is sampled from a baseline.
internal sealed class ResidentPeak : IDisposable
{
    private readonly Process _process = Process.GetCurrentProcess();
    private readonly Lock _gate = new();
    private readonly CancellationTokenSource _stop = new();
    private readonly long _baseline;
    private readonly Thread _sampler;
    private long _peak;

    private ResidentPeak()
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
        _process.Refresh();
        _baseline = _peak = _process.WorkingSet64;
        _sampler = new Thread(() =>
        {
            while (!_stop.Token.WaitHandle.WaitOne(TimeSpan.FromMilliseconds(10)))
            {
                Touch();
            }
        })
        {
            IsBackground = true,
            Name = "working set sampler",
        };
        _sampler.Start();
    }

    public static ResidentPeak Start() => new();

    public void Touch()
    {
        lock (_gate)
        {
            _process.Refresh();
            _peak = Math.Max(_peak, _process.WorkingSet64);
        }
    }

    public long Growth()
    {
        Touch();
        lock (_gate)
        {
            return Math.Max(0, _peak - _baseline);
        }
    }

    public void Dispose()
    {
        _stop.Cancel();
        _sampler.Join();
        _stop.Dispose();
        _process.Dispose();
    }
}
