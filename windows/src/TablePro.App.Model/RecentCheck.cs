namespace TablePro.App.Model;

// The core looks for a held key at most once a minute when a person asks (core ADR 0051, Key suites). A Check again
// that changes nothing says so until the next one can look.
public sealed class RecentCheck(Action changed, Func<Task>? wait = null)
{
    private readonly Func<Task> _wait = wait ?? (() => Task.Delay(TimeSpan.FromMinutes(1)));
    private int _check;

    public bool IsShown { get; private set; }

    public void Clear()
    {
        _check++;
        IsShown = false;
    }

    public async Task ShowAsync()
    {
        var check = ++_check;
        IsShown = true;
        changed();
        await _wait().ConfigureAwait(true);
        if (check == _check)
        {
            IsShown = false;
            changed();
        }
    }
}
