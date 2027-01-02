using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public enum JsonImportFormat
{
    Array,
    Lines,
}

public abstract record JsonCellPreview
{
    private JsonCellPreview()
    {
    }

    public sealed record Missing : JsonCellPreview
    {
        public static Missing Instance { get; } = new();
    }

    public sealed record Null : JsonCellPreview
    {
        public static Null Instance { get; } = new();
    }

    public sealed record Text(string Value) : JsonCellPreview;
}

public sealed record JsonPreview(
    IReadOnlyList<string> Headers,
    IReadOnlyList<IReadOnlyList<JsonCellPreview>> Rows,
    bool Truncated);

// A table's columns as a JSON or JSON Lines import writes them; RunAsync writes the import planned last, once.
public sealed class JsonImport : IDisposable
{
    private readonly Native.JsonImport _import;

    internal JsonImport(Native.JsonImport import)
    {
        _import = import;
        Columns = [.. import.Columns().Select(column => new ImportColumn(
            column.Name,
            column.TypeName,
            column.Nullable,
            column.HasDefault,
            column.ServerFilled,
            column.TakesEmpty))];
    }

    public IReadOnlyList<ImportColumn> Columns { get; }

    // The first records, keeping absent keys, JSON null, and scalar/nested text distinct.
    public async Task<JsonPreview> PreviewAsync(
        string path,
        JsonImportFormat format,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var native = Format(format);
        var preview = await CoreCall.RunAsync(() => _import.Preview(path, native))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return new JsonPreview(
            [.. preview.Headers],
            [.. preview.Rows.Select(row => (IReadOnlyList<JsonCellPreview>)[.. row.Select(Cell)])],
            preview.Truncated);
    }

    // Per column, the key whose name matches it, in any case; null leaves the column to its default.
    public IReadOnlyList<int?> SuggestMapping(IReadOnlyList<string> headers)
    {
        ArgumentNullException.ThrowIfNull(headers);
        string[] native = [.. headers];
        return [.. CoreCall.Run(() => _import.SuggestMapping(native)).Select(field => field is { } index ? (int?)checked((int)index) : null)];
    }

    // Reads the whole file. Mapping has one field per column, null for none; the plan replaces any before it.
    public async Task<CsvImportCheck> PlanAsync(
        string path,
        JsonImportFormat format,
        IReadOnlyList<int?> mapping,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(mapping);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var native = Format(format);
        uint?[] fields = [.. mapping.Select(field => field is { } index ? (uint?)checked((uint)index) : null)];
        var check = await CoreCall.RunAsync(() => _import.Plan(path, native, fields))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return check switch
        {
            Native.CsvImportCheck.Ready ready => new CsvImportCheck.Ready(
                Mapping.Count(ready.Rows),
                [.. ready.Statements],
                Mapping.Gate(ready.Gate))
            {
                Plan = ready.Plan,
            },
            Native.CsvImportCheck.RowRefused refused => new CsvImportCheck.RowRefused(new CsvRowFault(
                Mapping.Count(refused.Fault.Line),
                refused.Fault.Column,
                refused.Fault.Text,
                refused.Fault.Reason)),
            _ => CsvImportCheck.Empty.Instance,
        };
    }

    // Writes the plan PlanAsync gave, once, while no later plan replaced it. Confirmed says Safe Mode's question was
    // answered; a level saved since the plan refuses before anything is sent.
    public async Task<CsvImportOutcome> RunAsync(
        CsvImportCheck.Ready plan,
        bool confirmed,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(plan);
        var id = plan.Plan;
        var outcome = await CoreCall.RunAsync(token => _import.Run(id, confirmed, token), cancellationToken).ConfigureAwait(false);
        return outcome switch
        {
            Native.CsvImportOutcome.Imported imported => new CsvImportOutcome.Imported(Mapping.Count(imported.Rows)),
            Native.CsvImportOutcome.RolledBack rolledBack => new CsvImportOutcome.RolledBack(
                Mapping.Error(rolledBack.Error),
                Lines(rolledBack.Lines)),
            Native.CsvImportOutcome.Unknown unknown => new CsvImportOutcome.Unknown(
                Mapping.Error(unknown.Error),
                Lines(unknown.Lines)),
            _ => throw new InvalidOperationException("The core reported an import outcome this build does not know."),
        };
    }

    public void Dispose() => _import.Dispose();

    private static LineSpan? Lines(Native.LineSpan? lines) =>
        lines is { } span ? new LineSpan(Mapping.Count(span.First), Mapping.Count(span.Last)) : null;

    private static JsonCellPreview Cell(Native.JsonCellPreview cell) => cell switch
    {
        Native.JsonCellPreview.Null => JsonCellPreview.Null.Instance,
        Native.JsonCellPreview.Text text => new JsonCellPreview.Text(text.Value),
        _ => JsonCellPreview.Missing.Instance,
    };

    private static Native.JsonImportFormatTag Format(JsonImportFormat format) => format switch
    {
        JsonImportFormat.Lines => Native.JsonImportFormatTag.Lines,
        _ => Native.JsonImportFormatTag.Array,
    };
}
