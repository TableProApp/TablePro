using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed record NewTableColumnSpec(
    int Field,
    string Name,
    string TypeName,
    bool Nullable,
    bool PrimaryKey);

public sealed record NewTablePreview(
    IReadOnlyList<string> Headers,
    IReadOnlyList<IReadOnlyList<string>> Rows,
    bool Truncated,
    IReadOnlyList<NewTableColumnSpec> Columns,
    IReadOnlyList<string> TypeSuggestions);

public abstract record CsvNewTableCheck
{
    private CsvNewTableCheck()
    {
    }

    public sealed record Ready(long Rows, IReadOnlyList<string> Statements, SaveGate Gate) : CsvNewTableCheck
    {
        internal ulong Plan { get; init; }
    }

    public sealed record RowRefused(CsvRowFault Fault) : CsvNewTableCheck;
}

public abstract record CsvNewTableOutcome
{
    private CsvNewTableOutcome()
    {
    }

    public sealed record Imported(long Rows, bool TableCreated) : CsvNewTableOutcome;

    public sealed record RolledBack(CoreError Error, LineSpan? Lines, bool TableCreated) : CsvNewTableOutcome;

    public sealed record Unknown(CoreError Error, LineSpan? Lines, bool TableCreated) : CsvNewTableOutcome;
}

public sealed class CsvNewTableImport : IDisposable
{
    private readonly Native.CsvNewTableImport _import;

    internal CsvNewTableImport(Native.CsvNewTableImport import)
    {
        _import = import;
    }

    public async Task<NewTablePreview> PreviewAsync(
        string path,
        CsvOptions options,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(options);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var native = Options(options);
        var preview = await CoreCall.RunAsync(() => _import.Preview(path, native))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return new NewTablePreview(
            [.. preview.Headers],
            [.. preview.Rows.Select(row => (IReadOnlyList<string>)[.. row])],
            preview.Truncated,
            [.. preview.Columns.Select(col => new NewTableColumnSpec(
                checked((int)col.Field),
                col.Name,
                col.TypeName,
                col.Nullable,
                col.PrimaryKey))],
            [.. preview.TypeSuggestions]);
    }

    public async Task<CsvNewTableCheck> PlanAsync(
        string path,
        string? schema,
        string tableName,
        CsvOptions options,
        IReadOnlyList<NewTableColumnSpec> columns,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(tableName);
        ArgumentNullException.ThrowIfNull(options);
        ArgumentNullException.ThrowIfNull(columns);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var nativeOptions = Options(options);
        Native.NewTableColumnArg[] nativeColumns =
        [
            .. columns.Select(col => new Native.NewTableColumnArg(
                checked((uint)col.Field),
                col.Name,
                col.TypeName,
                col.Nullable,
                col.PrimaryKey)),
        ];
        var check = await CoreCall.RunAsync(
                () => _import.Plan(path, schema, tableName, nativeOptions, nativeColumns))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return check switch
        {
            Native.CsvNewTableCheck.Ready ready => new CsvNewTableCheck.Ready(
                Mapping.Count(ready.Rows),
                [.. ready.Statements],
                Mapping.Gate(ready.Gate))
            {
                Plan = ready.Plan,
            },
            Native.CsvNewTableCheck.RowRefused refused => new CsvNewTableCheck.RowRefused(new CsvRowFault(
                Mapping.Count(refused.Fault.Line),
                refused.Fault.Column,
                refused.Fault.Text,
                refused.Fault.Reason)),
            _ => throw new InvalidOperationException("The core reported a new-table import check this build does not know."),
        };
    }

    public async Task<CsvNewTableOutcome> RunAsync(
        CsvNewTableCheck.Ready plan,
        bool confirmed,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(plan);
        var id = plan.Plan;
        var outcome = await CoreCall.RunAsync(token => _import.Run(id, confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.CsvNewTableOutcome.Imported imported => new CsvNewTableOutcome.Imported(
                Mapping.Count(imported.Rows),
                imported.TableCreated),
            Native.CsvNewTableOutcome.RolledBack rolledBack => new CsvNewTableOutcome.RolledBack(
                Mapping.Error(rolledBack.Error),
                Lines(rolledBack.Lines),
                rolledBack.TableCreated),
            Native.CsvNewTableOutcome.Unknown unknown => new CsvNewTableOutcome.Unknown(
                Mapping.Error(unknown.Error),
                Lines(unknown.Lines),
                unknown.TableCreated),
            _ => throw new InvalidOperationException("The core reported a new-table import outcome this build does not know."),
        };
    }

    public void Dispose() => _import.Dispose();

    private static LineSpan? Lines(Native.LineSpan? lines) =>
        lines is { } span ? new LineSpan(Mapping.Count(span.First), Mapping.Count(span.Last)) : null;

    private static Native.CsvReadOptions Options(CsvOptions options) => new(
        options.Delimiter switch
        {
            CsvDelimiter.Semicolon => Native.CsvDelimiterTag.Semicolon,
            CsvDelimiter.Tab => Native.CsvDelimiterTag.Tab,
            CsvDelimiter.Pipe => Native.CsvDelimiterTag.Pipe,
            _ => Native.CsvDelimiterTag.Comma,
        },
        options.HasHeader,
        options.NullText ?? string.Empty);
}
