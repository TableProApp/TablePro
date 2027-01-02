using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed record XlsxSheet(string Name);

public sealed record XlsxOptions(int SheetIndex, bool HasHeader, string NullText)
{
    public static XlsxOptions Default { get; } = new(SheetIndex: 0, HasHeader: true, NullText: string.Empty);
}

// A table's columns as an XLSX import writes them; RunAsync writes the import planned last, once.
public sealed class XlsxImport : IDisposable
{
    private readonly Native.XlsxImport _import;

    internal XlsxImport(Native.XlsxImport import)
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

    public async Task<IReadOnlyList<XlsxSheet>> ListSheetsAsync(string path, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var sheets = await CoreCall.RunAsync(() => _import.Sheets(path))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return [.. sheets.Select(sheet => new XlsxSheet(sheet.Name))];
    }

    public async Task<CsvPreview> PreviewAsync(string path, XlsxOptions options, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(options);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var native = Options(options);
        var preview = await CoreCall.RunAsync(() => _import.Preview(path, native))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return new CsvPreview(
            [.. preview.Headers],
            [.. preview.Rows.Select(row => (IReadOnlyList<string>)[.. row])],
            preview.Truncated);
    }

    public IReadOnlyList<int?> SuggestMapping(IReadOnlyList<string> headers)
    {
        ArgumentNullException.ThrowIfNull(headers);
        string[] native = [.. headers];
        return
        [
            .. CoreCall.Run(() => _import.SuggestMapping(native))
                .Select(field => field is { } index ? (int?)checked((int)index) : null),
        ];
    }

    public async Task<CsvImportCheck> PlanAsync(
        string path,
        XlsxOptions options,
        IReadOnlyList<int?> mapping,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(options);
        ArgumentNullException.ThrowIfNull(mapping);
        Utf8Text.RequirePath(path);
        cancellationToken.ThrowIfCancellationRequested();
        var native = Options(options);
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
            Native.CsvImportCheck.Empty => CsvImportCheck.Empty.Instance,
            Native.CsvImportCheck.RowRefused refused => new CsvImportCheck.RowRefused(new CsvRowFault(
                Mapping.Count(refused.Fault.Line),
                refused.Fault.Column,
                refused.Fault.Text,
                refused.Fault.Reason)),
            _ => throw new InvalidOperationException("Unexpected XLSX import check result."),
        };
    }

    public async Task<CsvImportOutcome> RunAsync(
        CsvImportCheck.Ready planned,
        bool confirmed = false,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(planned);
        var id = planned.Plan;
        var outcome = await CoreCall.RunAsync(token => _import.Run(id, confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.CsvImportOutcome.Imported imported => new CsvImportOutcome.Imported(Mapping.Count(imported.Rows)),
            Native.CsvImportOutcome.RolledBack rolled => new CsvImportOutcome.RolledBack(
                Mapping.Error(rolled.Error),
                rolled.Lines is { } lines ? new LineSpan(Mapping.Count(lines.First), Mapping.Count(lines.Last)) : null),
            Native.CsvImportOutcome.Unknown unknown => new CsvImportOutcome.Unknown(
                Mapping.Error(unknown.Error),
                unknown.Lines is { } lines ? new LineSpan(Mapping.Count(lines.First), Mapping.Count(lines.Last)) : null),
            _ => throw new InvalidOperationException("Unexpected XLSX import outcome."),
        };
    }

    public void Dispose() => _import.Dispose();

    private static Native.XlsxReadOptions Options(XlsxOptions options)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(options.SheetIndex);
        return new(checked((uint)options.SheetIndex), options.HasHeader, options.NullText);
    }
}
