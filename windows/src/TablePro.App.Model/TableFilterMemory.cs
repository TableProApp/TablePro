using TablePro.Interop;

namespace TablePro.App.Model;

// The filters a table tab reads and keeps, scoped to one connection and database.
public interface ITableFilters
{
    TableFilter? Recall(TableName table);

    // Null forgets the table's filter, as Clear does.
    void Remember(TableName table, TableFilter? filter);
}

public sealed record TableFilterFile
{
    public Dictionary<string, SavedFilter> Tables { get; set; } = [];
}

// The last filter applied to each table, per connection, database, schema and table, as macOS keeps it, so a table
// opened again reads with it. One file for every connection, written whole on each change.
public sealed class TableFilterMemory : ITableMemory
{
    private readonly string _path;
    private readonly Lock _lock = new();
    private Dictionary<string, SavedFilter>? _tables;

    public TableFilterMemory(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        _path = path;
    }

    // A saved connection by its id, a file opened without saving by its path; database is the one the session is in.
    public static string ConnectionKey(Guid? connectionId, string? filePath) =>
        connectionId is { } id ? "id:" + id.ToString("D") : "file:" + (filePath ?? string.Empty);

    // A team's copy by its team and the id the team stores, which no saved connection's key can take.
    public static string ConnectionKey(SessionTeamRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return "team:" + row.Team + "/" + row.Item.ToLowerInvariant();
    }

    public static string ConnectionKey(SessionConnection opened)
    {
        ArgumentNullException.ThrowIfNull(opened);
        return opened.TeamRow is { } row ? ConnectionKey(row) : ConnectionKey(opened.ConnectionId, opened.FilePath);
    }

    public ITableFilters For(string connection, string? database) => For(() => connection, database);

    // The key is asked for at each use, since an open tab's connection can be saved under another one.
    public ITableFilters For(Func<string> connection, string? database) => new Scope(this, connection, database);

    public TableFilter? Recall(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        lock (_lock)
        {
            return Tables().GetValueOrDefault(Key(connection, database, table.Schema, table.Name))?.ToFilter();
        }
    }

    public void Remember(string connection, string? database, TableName table, TableFilter? filter)
    {
        ArgumentNullException.ThrowIfNull(table);
        var key = Key(connection, database, table.Schema, table.Name);
        lock (_lock)
        {
            var tables = Tables();
            var kept = tables.GetValueOrDefault(key)?.ToFilter();
            if (filter is null ? !tables.ContainsKey(key) : TableFilters.Same(kept, filter))
            {
                return;
            }

            if (filter is null)
            {
                tables.Remove(key);
            }
            else
            {
                tables[key] = SavedFilter.From(filter);
            }

            Write(tables);
        }
    }

    // A dropped table's filter goes with it, so a table made again under its name starts unfiltered.
    public void ForgetTable(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        Remember(connection, database, table, null);
    }

    // Every table of a dropped schema, or of a dropped database where the server's databases are its schemas.
    public void ForgetSchema(string connection, string? database, string schema)
    {
        ArgumentNullException.ThrowIfNull(schema);
        ForgetPrefix(Part(connection) + "." + Part(database) + "." + Part(schema) + ".");
    }

    // Every table of a dropped database whose schemas are its own.
    public void ForgetDatabase(string connection, string database)
    {
        ArgumentNullException.ThrowIfNull(database);
        ForgetPrefix(Part(connection) + "." + Part(database) + ".");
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
            return !TableMemoryKey.Forget(tables, connections) || Write(tables);
        }
    }

    public void CarryConnection(string before, string after, bool keep)
    {
        lock (_lock)
        {
            var tables = Tables();
            if (TableMemoryKey.Carry(tables, before, after, keep))
            {
                Write(tables);
            }
        }
    }

    // The schemas holding a kept filter under the connection and database; null for a table named with no schema.
    public IReadOnlyList<string?> SchemasWithFilters(string connection, string? database)
    {
        var prefix = Part(connection) + "." + Part(database) + ".";
        lock (_lock)
        {
            return [.. Tables().Keys
                .Where(key => key.StartsWith(prefix, StringComparison.Ordinal))
                .Select(key => key[prefix.Length..].Split('.')[0])
                .Distinct(StringComparer.Ordinal)
                .Select(part => part.Length == 0 ? null : Uri.UnescapeDataString(part))];
        }
    }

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

            Write(tables);
        }
    }

    private static string Key(string connection, string? database, string? schema, string table) =>
        TableMemoryKey.Of(connection, database, schema, table);

    private static string Part(string? part) => TableMemoryKey.Part(part);

    private Dictionary<string, SavedFilter> Tables() =>
        _tables ??= JsonFile.Read(_path, ModelJson.Default.TableFilterFile)?.Tables is { } read
            ? new Dictionary<string, SavedFilter>(read, StringComparer.Ordinal)
            : new Dictionary<string, SavedFilter>(StringComparer.Ordinal);

    // A file another program holds keeps the filter in memory until the next change writes it.
    private bool Write(Dictionary<string, SavedFilter> tables)
    {
        try
        {
            JsonFile.Write(_path, new TableFilterFile { Tables = tables }, ModelJson.Default.TableFilterFile);
            return true;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    private sealed class Scope(TableFilterMemory memory, Func<string> connection, string? database) : ITableFilters
    {
        public TableFilter? Recall(TableName table) => memory.Recall(connection(), database, table);

        public void Remember(TableName table, TableFilter? filter) => memory.Remember(connection(), database, table, filter);
    }
}

// Per connection, database, schema and table, as macOS keys what it keeps of a table.
internal static class TableMemoryKey
{
    public static string Of(string connection, string? database, string? schema, string table) =>
        $"{Part(connection)}.{Part(database)}.{Part(schema)}.{Part(table)}";

    // Escaped dots included, which EscapeDataString leaves, so a dot in a name cannot make two tables one key.
    public static string Part(string? part) =>
        Uri.EscapeDataString(part ?? string.Empty).Replace(".", "%2E", StringComparison.Ordinal);

    // Keys, or the core's scopes, which start the same way.
    public static IReadOnlyList<string> Connections(IEnumerable<string> keys) =>
        [.. keys.Select(key => key.Split('.')[0]).Distinct(StringComparer.Ordinal).Select(Uri.UnescapeDataString)];

    // True when something was there.
    public static bool Forget<T>(Dictionary<string, T> tables, IEnumerable<string> connections)
    {
        var gone = connections.Select(Part).ToHashSet(StringComparer.Ordinal);
        var keys = tables.Keys.Where(key => gone.Contains(key.Split('.')[0])).ToList();
        keys.ForEach(key => tables.Remove(key));
        return keys.Count > 0;
    }

    // As the core's carry_scopes does for the files it keeps.
    public static bool Carry<T>(Dictionary<string, T> tables, string from, string to, bool keep)
    {
        var (old, next) = (Part(from) + ".", Part(to) + ".");
        if (old == next)
        {
            return false;
        }

        var keys = tables.Keys.Where(key => key.StartsWith(old, StringComparison.Ordinal)).ToList();
        var changed = !keep && keys.Count > 0;
        foreach (var key in keys)
        {
            changed |= tables.TryAdd(next + key[old.Length..], tables[key]);
            if (!keep)
            {
                tables.Remove(key);
            }
        }

        return changed;
    }
}
