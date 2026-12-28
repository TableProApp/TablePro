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
        var native = await CoreProgress.FollowAsync(
                CoreCall.RunAsync(token => Handle.ReadDiagram(schema, counter, token), cancellationToken),
                () => new DiagramReadProgress(Mapping.Count(counter.Done()), Mapping.Count(counter.Total())),
                progress)
            .ConfigureAwait(false);
        return new SchemaDiagram(native);
    }
}
