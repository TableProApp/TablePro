using TablePro.Interop;

namespace TablePro.App.Model;

// The columns a foreign key's picker shows beside each key, scoped to one connection and database.
public interface IReferenceLabels
{
    // Null for a table nobody chose for; empty where the keys alone were chosen.
    IReadOnlyList<string>? Recall(TableName table);

    void Remember(TableName table, IReadOnlyList<string> columns);
}

public sealed record ReferenceLabelFile
{
    public Dictionary<string, IReadOnlyList<string>> Tables { get; set; } = [];
}

// Kept for the table the keys point at, as on macOS: every key into users shows the same columns of it.
public sealed class ReferenceLabelMemory : TableMemory<IReadOnlyList<string>>
{
    private readonly string _path;

    public ReferenceLabelMemory(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        _path = path;
    }

    public IReferenceLabels For(Func<string> connection, string? database) => new Scope(this, connection, database);

    public IReadOnlyList<string>? Recall(string connection, string? database, TableName table) =>
        Find(connection, database, table);

    public void Remember(string connection, string? database, TableName table, IReadOnlyList<string> columns)
    {
        ArgumentNullException.ThrowIfNull(columns);
        Keep(connection, database, table, [.. columns]);
    }

    public void ForgetTable(string connection, string? database, TableName table) =>
        Keep(connection, database, table, null);

    public IReadOnlyList<string?> SchemasWithLabels(string connection, string? database) => Schemas(connection, database);

    protected override Dictionary<string, IReadOnlyList<string>>? ReadFile() =>
        JsonFile.Read(_path, ModelJson.Default.ReferenceLabelFile)?.Tables;

    protected override void WriteFile(Dictionary<string, IReadOnlyList<string>> tables) =>
        JsonFile.Write(_path, new ReferenceLabelFile { Tables = tables }, ModelJson.Default.ReferenceLabelFile);

    protected override bool Same(IReadOnlyList<string> left, IReadOnlyList<string> right) =>
        left.SequenceEqual(right, StringComparer.Ordinal);

    private sealed class Scope(ReferenceLabelMemory memory, Func<string> connection, string? database) : IReferenceLabels
    {
        public IReadOnlyList<string>? Recall(TableName table) => memory.Recall(connection(), database, table);

        public void Remember(TableName table, IReadOnlyList<string> columns) =>
            memory.Remember(connection(), database, table, columns);
    }
}
