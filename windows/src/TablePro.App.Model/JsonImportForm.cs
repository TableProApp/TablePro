using TablePro.Interop;

namespace TablePro.App.Model;

public sealed record JsonPreviewSummary(int Fields, int Rows, bool Truncated);

public sealed record JsonColumnLine(
    ImportColumn Column,
    int? Field,
    CsvColumnNote Note,
    IReadOnlyList<CsvSample> Samples);

// The JSON/JSON Lines import dialog's state: chosen format, preview records, and a key mapped per table column.
public sealed class JsonImportForm
{
    private readonly int?[] _mapping;
    private int _read;

    public JsonImportForm(IReadOnlyList<ImportColumn> columns, string filePath)
    {
        ArgumentNullException.ThrowIfNull(columns);
        ArgumentException.ThrowIfNullOrEmpty(filePath);
        Columns = columns;
        FilePath = filePath;
        Format = FormatFor(filePath);
        _mapping = new int?[columns.Count];
    }

    public IReadOnlyList<ImportColumn> Columns { get; }

    public string FilePath { get; }

    public string FileName => Path.GetFileName(FilePath);

    public JsonImportFormat Format { get; private set; }

    public JsonPreview? Preview { get; private set; }

    public CoreError? ReadError { get; private set; }

    public bool IsReading { get; private set; }

    public bool IsPlanning { get; set; }

    public IReadOnlyList<CsvField> Fields { get; private set; } = [];

    public IReadOnlyList<int?> Mapping => _mapping;

    public CsvImportState State
    {
        get
        {
            if (IsReading || (Preview is null && ReadError is null))
            {
                return CsvImportState.Reading;
            }

            if (Preview is not { } preview)
            {
                return CsvImportState.Failed;
            }

            if (preview.Rows.Count == 0)
            {
                return CsvImportState.NoRows;
            }

            return _mapping.Any(mapped => mapped is not null) ? CsvImportState.Ready : CsvImportState.NothingMapped;
        }
    }

    public bool CanImport => State == CsvImportState.Ready && !IsPlanning;

    public JsonPreviewSummary? Summary => Preview is { } preview
        ? new JsonPreviewSummary(preview.Headers.Count, preview.Rows.Count, preview.Truncated)
        : null;

    public static JsonImportFormat FormatFor(string filePath)
    {
        var extension = Path.GetExtension(filePath);
        return string.Equals(extension, ".jsonl", StringComparison.OrdinalIgnoreCase)
            || string.Equals(extension, ".ndjson", StringComparison.OrdinalIgnoreCase)
            ? JsonImportFormat.Lines
            : JsonImportFormat.Array;
    }

    public int Read(JsonImportFormat format)
    {
        Format = format;
        IsReading = true;
        return ++_read;
    }

    public bool Show(int read, JsonPreview preview, IReadOnlyList<int?> suggested)
    {
        ArgumentNullException.ThrowIfNull(preview);
        ArgumentNullException.ThrowIfNull(suggested);
        if (read != _read)
        {
            return false;
        }

        IsReading = false;
        Preview = preview;
        ReadError = null;
        Fields = [.. Enumerable.Range(0, preview.Headers.Count).Select(index => new CsvField(
            index,
            !string.IsNullOrWhiteSpace(preview.Headers[index]) ? CsvImportForm.Clip(preview.Headers[index]) : null,
            FirstSample(preview, index)))];
        for (var column = 0; column < _mapping.Length; column++)
        {
            Map(column, column < suggested.Count ? suggested[column] : null);
        }

        return true;
    }

    public bool Fail(int read, CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        if (read != _read)
        {
            return false;
        }

        IsReading = false;
        Preview = null;
        ReadError = error;
        Fields = [];
        Array.Clear(_mapping);
        return true;
    }

    public void Map(int column, int? field)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(column, _mapping.Length);
        _mapping[column] = Columns[column].ServerFilled || field is not { } index || index < 0 || index >= Fields.Count
            ? null
            : index;
    }

    // The dialog lists Skip first, then field n at n + 1.
    public int Choice(int column) => _mapping[column] is { } field ? field + 1 : 0;

    public void Choose(int column, int choice) => Map(column, choice > 0 ? choice - 1 : null);

    public JsonColumnLine Line(int column)
    {
        var info = Columns[column];
        var field = _mapping[column];
        var note = info.ServerFilled ? CsvColumnNote.ServerFilled
            : field is not null ? CsvColumnNote.Samples
            : info.HasDefault ? CsvColumnNote.UsesDefault
            : CsvColumnNote.LeftOut;
        return new JsonColumnLine(info, field, note, field is { } index ? Samples(info, index) : []);
    }

    private static string? FirstSample(JsonPreview preview, int field)
    {
        foreach (var row in preview.Rows)
        {
            if (field < row.Count && row[field] is JsonCellPreview.Text text && text.Value.Length > 0)
            {
                return CsvImportForm.Clip(text.Value);
            }
        }

        return null;
    }

    private IReadOnlyList<CsvSample> Samples(ImportColumn column, int field) =>
        Preview is not { } preview
            ? []
            : [.. preview.Rows
                .Where(row => field < row.Count)
                .Select(row => Sample(column, row[field]))
                .Where(sample => sample is not null)
                .Take(CsvImportForm.SampleCount)
                .Cast<CsvSample>()];

    private static CsvSample? Sample(ImportColumn column, JsonCellPreview cell) => cell switch
    {
        JsonCellPreview.Missing => column.HasDefault ? new CsvSample(CsvSampleKind.Default, string.Empty) : null,
        JsonCellPreview.Null when !column.Nullable && column.HasDefault =>
            new CsvSample(CsvSampleKind.Default, string.Empty),
        JsonCellPreview.Null => new CsvSample(CsvSampleKind.Null, string.Empty),
        JsonCellPreview.Text { Value.Length: 0 } when column.TakesEmpty =>
            new CsvSample(CsvSampleKind.Empty, string.Empty),
        JsonCellPreview.Text text => new CsvSample(CsvSampleKind.Text, CsvImportForm.Clip(text.Value)),
        _ => null,
    };
}
