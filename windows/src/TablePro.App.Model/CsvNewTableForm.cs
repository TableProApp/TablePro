using TablePro.Interop;

namespace TablePro.App.Model;

public sealed class CsvNewTableColumnDraft
{
    public CsvNewTableColumnDraft(NewTableColumnSpec spec)
    {
        ArgumentNullException.ThrowIfNull(spec);
        Field = spec.Field;
        Include = true;
        Name = spec.Name;
        TypeName = spec.TypeName;
        Nullable = spec.Nullable;
        PrimaryKey = spec.PrimaryKey;
    }

    public int Field { get; }

    public bool Include { get; set; }

    public bool IncludeEdited { get; set; }

    public string Name { get; set; }

    public bool NameEdited { get; set; }

    public string TypeName { get; set; }

    public bool TypeEdited { get; set; }

    public bool Nullable { get; set; }

    public bool NullableEdited { get; set; }

    public bool PrimaryKey { get; set; }

    public bool PrimaryKeyEdited { get; set; }

    public NewTableColumnSpec ToSpec() =>
        new(Field, Name.Trim(), TypeName.Trim(), Nullable && !PrimaryKey, PrimaryKey);
}

// State for the Import CSV into New Table dialog: preserves user edits across option changes.
public sealed class CsvNewTableForm
{
    private int _read;

    public CsvNewTableForm(string filePath, string? schema)
    {
        ArgumentException.ThrowIfNullOrEmpty(filePath);
        FilePath = filePath;
        Schema = schema;
        TableName = DefaultTableName(filePath);
        Options = CsvOptions.Default with { Delimiter = CsvImportForm.DelimiterFor(filePath) };
    }

    public string FilePath { get; }

    public string FileName => Path.GetFileName(FilePath);

    public string? Schema { get; }

    public string TableName { get; set; }

    public CsvOptions Options { get; private set; }

    public NewTablePreview? Preview { get; private set; }

    public CoreError? ReadError { get; private set; }

    public bool IsReading { get; private set; }

    public bool IsPlanning { get; set; }

    public List<CsvNewTableColumnDraft> Columns { get; private set; } = [];

    public IReadOnlyList<string> TypeSuggestions => Preview?.TypeSuggestions ?? [];

    public bool HasIncludedColumns => Columns.Any(col => col.Include);

    public bool HasDuplicateColumnNames
    {
        get
        {
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var col in Columns.Where(col => col.Include))
            {
                var name = col.Name.Trim();
                if (name.Length > 0 && !seen.Add(name))
                {
                    return true;
                }
            }

            return false;
        }
    }

    public bool HasBlankIncludedColumnName =>
        Columns.Any(col => col.Include && string.IsNullOrWhiteSpace(col.Name));

    public bool CanImport =>
        !IsReading
        && !IsPlanning
        && Preview is not null
        && ReadError is null
        && !string.IsNullOrWhiteSpace(TableName)
        && HasIncludedColumns
        && !HasBlankIncludedColumnName
        && !HasDuplicateColumnNames;

    public IReadOnlyList<NewTableColumnSpec> IncludedSpecs() =>
        [.. Columns.Where(col => col.Include).Select(col => col.ToSpec())];

    public static string DefaultTableName(string filePath)
    {
        var stem = Path.GetFileNameWithoutExtension(filePath).Trim();
        return stem.Length > 0 ? stem : "imported_table";
    }

    public int Read(CsvDelimiter delimiter, bool hasHeader)
    {
        Options = Options with { Delimiter = delimiter, HasHeader = hasHeader };
        IsReading = true;
        return ++_read;
    }

    public void SetNullText(string text) => Options = Options with { NullText = text ?? string.Empty };

    public bool Show(int read, NewTablePreview preview)
    {
        ArgumentNullException.ThrowIfNull(preview);
        if (read != _read)
        {
            return false;
        }

        IsReading = false;
        Preview = preview;
        ReadError = null;
        var priorByField = Columns.ToDictionary(col => col.Field);
        Columns =
        [
            .. preview.Columns.Select(spec =>
            {
                var draft = new CsvNewTableColumnDraft(spec);
                if (priorByField.TryGetValue(spec.Field, out var prior))
                {
                    if (prior.IncludeEdited)
                    {
                        draft.Include = prior.Include;
                        draft.IncludeEdited = true;
                    }

                    if (prior.NameEdited)
                    {
                        draft.Name = prior.Name;
                        draft.NameEdited = true;
                    }

                    if (prior.TypeEdited)
                    {
                        draft.TypeName = prior.TypeName;
                        draft.TypeEdited = true;
                    }

                    if (prior.PrimaryKeyEdited)
                    {
                        draft.PrimaryKey = prior.PrimaryKey;
                        draft.PrimaryKeyEdited = true;
                    }

                    if (prior.NullableEdited)
                    {
                        draft.Nullable = prior.Nullable;
                        draft.NullableEdited = true;
                    }
                }

                return draft;
            }),
        ];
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
        Columns = [];
        return true;
    }
}
