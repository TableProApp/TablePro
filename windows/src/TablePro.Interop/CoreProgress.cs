namespace TablePro.Interop;

internal static class CoreProgress
{
    private static readonly TimeSpan Interval = TimeSpan.FromMilliseconds(250);

    // Reads the core's counters a few times a second. The last read comes after the work was seen to end, since it can
    // end right after a read.
    public static async Task<TResult> FollowAsync<TResult, TProgress>(
        Task<TResult> work,
        Func<TProgress> read,
        IProgress<TProgress>? progress)
        where TProgress : struct, IEquatable<TProgress>
    {
        if (progress is null)
        {
            return await work.ConfigureAwait(false);
        }

        using var timer = new PeriodicTimer(Interval);
        TProgress? reported = null;
        bool ended;
        do
        {
            ended = work.IsCompleted;
            if (!ended)
            {
                await Task.WhenAny(work, timer.WaitForNextTickAsync().AsTask()).ConfigureAwait(false);
            }

            var latest = read();
            if (reported is not { } last || !latest.Equals(last))
            {
                reported = latest;
                progress.Report(latest);
            }
        }
        while (!ended);

        return await work.ConfigureAwait(false);
    }
}
