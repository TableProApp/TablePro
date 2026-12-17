namespace TablePro.App.Model;

// The folder a new shell opened from a terminal tab starts in (core ADR 0139).
public static class TerminalFolder
{
    // A folder on a network drive that stopped answering holds its check for minutes, so the shell starts at home instead.
    public static readonly TimeSpan Wait = TimeSpan.FromSeconds(1);

    public static async Task<string?> WithinAsync(Func<string?> lookup, TimeSpan limit)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        // A thread of its own, so one that never answers costs the pool none.
        var answer = Task.Factory.StartNew(
            lookup,
            CancellationToken.None,
            TaskCreationOptions.LongRunning | TaskCreationOptions.DenyChildAttach,
            TaskScheduler.Default);
        return await Task.WhenAny(answer, Task.Delay(limit)).ConfigureAwait(false) == answer
            ? await answer.ConfigureAwait(false)
            : null;
    }
}
