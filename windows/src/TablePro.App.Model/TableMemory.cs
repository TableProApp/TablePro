using TablePro.Interop;

namespace TablePro.App.Model;

// One value per table in a file for every connection, written whole on each change.
public abstract class TableMemory<T> : ITableMemory
    where T : class
{
    private readonly Lock _lock = new();
    private Dictionary<string, T>? _tables;

    public void ForgetSchema(string connection, string? database, string schema)
    {
        ArgumentNullException.ThrowIfNull(schema);
        ForgetPrefix(Prefix(connection, database) + TableMemoryKey.Part(schema) + ".");
    }

    public void ForgetDatabase(string connection, string database)
    {
        ArgumentNullException.ThrowIfNull(database);
        ForgetPrefix(Prefix(connection, database));
    }

    public IReadOnlyList<string> Connections()
    {
        lock (_lock)
        {
            return TableMemoryKey.Connections(Tables().Keys);
        }
    }

    // Each connection's tables in every one of its databases.
    public bool ForgetConnections(IReadOnlyCollection<string> connections)
    {
        ArgumentNullException.ThrowIfNull(connections);
        lock (_lock)
        {
            var tables = Tables();
            return !TableMemoryKey.Forget(tables, connections) || TryWrite(tables);
        }
    }

    public void CarryConnection(string before, string after, bool keep)
    {
        lock (_lock)
        {
            var tables = Tables();
            if (TableMemoryKey.Carry(tables, before, after, keep))
            {
                TryWrite(tables);
            }
        }
    }

    protected abstract Dictionary<string, T>? ReadFile();

    protected abstract void WriteFile(Dictionary<string, T> tables);

    protected abstract bool Same(T left, T right);

    protected T? Find(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        lock (_lock)
        {
            return Tables().GetValueOrDefault(TableMemoryKey.Of(connection, database, table.Schema, table.Name));
        }
    }

    // Null forgets the table.
    protected void Keep(string connection, string? database, TableName table, T? value)
    {
        ArgumentNullException.ThrowIfNull(table);
        var key = TableMemoryKey.Of(connection, database, table.Schema, table.Name);
        lock (_lock)
        {
            var tables = Tables();
            var kept = tables.GetValueOrDefault(key);
            if (value is null ? kept is null : kept is not null && Same(kept, value))
            {
                return;
            }

            if (value is null)
            {
                tables.Remove(key);
            }
            else
            {
                tables[key] = value;
            }

            TryWrite(tables);
        }
    }

    // The schemas holding something under the connection and database; null for a table named with no schema.
    protected IReadOnlyList<string?> Schemas(string connection, string? database)
    {
        var prefix = Prefix(connection, database);
        lock (_lock)
        {
            return [.. Tables().Keys
                .Where(key => key.StartsWith(prefix, StringComparison.Ordinal))
                .Select(key => key[prefix.Length..].Split('.')[0])
                .Distinct(StringComparer.Ordinal)
                .Select(part => part.Length == 0 ? null : Uri.UnescapeDataString(part))];
        }
    }

    private static string Prefix(string connection, string? database) =>
        TableMemoryKey.Part(connection) + "." + TableMemoryKey.Part(database) + ".";

    private void ForgetPrefix(string prefix)
    {
        lock (_lock)
        {
            var tables = Tables();
            var gone = tables.Keys.Where(key => key.StartsWith(prefix, StringComparison.Ordinal)).ToList();
            if (gone.Count == 0)
            {
                return;
            }

            foreach (var key in gone)
            {
                tables.Remove(key);
            }

            TryWrite(tables);
        }
    }

    private Dictionary<string, T> Tables() =>
        _tables ??= ReadFile() is { } read
            ? new Dictionary<string, T>(read, StringComparer.Ordinal)
            : new Dictionary<string, T>(StringComparer.Ordinal);

    // A file another program holds keeps the change in memory until the next one writes it.
    private bool TryWrite(Dictionary<string, T> tables)
    {
        try
        {
            WriteFile(tables);
            return true;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}
