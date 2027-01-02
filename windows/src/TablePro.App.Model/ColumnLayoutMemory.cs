using TablePro.Interop;

namespace TablePro.App.Model;

// The column layouts a table tab reads and keeps, scoped to one connection and database.
public interface ITableColumns
{
    ColumnLayout Recall(TableName table);

    void Remember(TableName table, ColumnLayout layout);
}

public sealed record ColumnLayoutFile
{
    public Dictionary<string, ColumnLayout> Tables { get; set; } = [];
}

// Each table's column order, hidden columns and frozen count, as macOS keeps a table's column layout, so a table opened
// again shows its columns as they were left.
public sealed class ColumnLayoutMemory : TableMemory<ColumnLayout>
{
    private readonly string _path;

    public ColumnLayoutMemory(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        _path = path;
    }

    public ITableColumns For(string connection, string? database) => For(() => connection, database);

    public ITableColumns For(Func<string> connection, string? database) => new Scope(this, connection, database);

    public ColumnLayout Recall(string connection, string? database, TableName table) =>
        Find(connection, database, table) ?? ColumnLayout.Default;

    // The default layout forgets the table, as Reset Columns does.
    public void Remember(string connection, string? database, TableName table, ColumnLayout layout)
    {
        ArgumentNullException.ThrowIfNull(layout);
        Keep(connection, database, table, layout.IsDefault ? null : layout);
    }

    // A dropped table's layout goes with it, so a table made again under its name starts with its own columns.
    public void ForgetTable(string connection, string? database, TableName table) =>
        Keep(connection, database, table, null);

    public IReadOnlyList<string?> SchemasWithLayouts(string connection, string? database) => Schemas(connection, database);

    protected override Dictionary<string, ColumnLayout>? ReadFile() =>
        JsonFile.Read(_path, ModelJson.Default.ColumnLayoutFile)?.Tables;

    protected override void WriteFile(Dictionary<string, ColumnLayout> tables) =>
        JsonFile.Write(_path, new ColumnLayoutFile { Tables = tables }, ModelJson.Default.ColumnLayoutFile);

    protected override bool Same(ColumnLayout left, ColumnLayout right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        return left.Frozen == right.Frozen
            && left.Order.SequenceEqual(right.Order, StringComparer.Ordinal)
            && left.Hidden.SequenceEqual(right.Hidden, StringComparer.Ordinal);
    }

    private sealed class Scope(ColumnLayoutMemory memory, Func<string> connection, string? database) : ITableColumns
    {
        public ColumnLayout Recall(TableName table) => memory.Recall(connection(), database, table);

        public void Remember(TableName table, ColumnLayout layout) => memory.Remember(connection(), database, table, layout);
    }
}
