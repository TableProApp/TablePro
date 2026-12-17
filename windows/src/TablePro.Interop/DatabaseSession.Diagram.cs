using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed partial class DatabaseSession
{
    // Every table of the schema, or of the connection's default one when null, two at a time with their columns, keys
    // and indexes; one table that fails fails the read (core/docs/decisions/0130-the-er-diagram-lives-in-the-core.md).
    public async Task<SchemaDiagram> ReadDiagramAsync(
        string? schema,
        IProgress<DiagramReadProgress>? progress = null,
        CancellationToken cancellationToken = default)
    {
        using var counter = new Native.DiagramProgress();
        var read = CoreCall.RunAsync(token => Handle.ReadDiagram(schema, counter, token), cancellationToken);
        var reported = new DiagramReadProgress(-1, -1);
        void Report()
        {
            var latest = new DiagramReadProgress(Mapping.Count(counter.Done()), Mapping.Count(counter.Total()));
            if (latest != reported)
            {
                reported = latest;
                progress?.Report(latest);
            }
        }

        if (progress is not null)
        {
            using var timer = new PeriodicTimer(ProgressInterval);
            while (!read.IsCompleted)
            {
                var tick = timer.WaitForNextTickAsync(CancellationToken.None).AsTask();
                await Task.WhenAny(read, tick).ConfigureAwait(false);
                Report();
            }
        }

        var native = await read.ConfigureAwait(false);
        // A read faster than the first tick still says how many tables it read.
        Report();
        return new SchemaDiagram(native);
    }
}
