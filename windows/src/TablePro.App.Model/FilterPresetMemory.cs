using TablePro.Interop;

namespace TablePro.App.Model;

// One table's filter presets and its default filter, scoped to one connection and database. A change the file refuses
// throws, and nothing of it is kept.
public interface ITableFilterPresets
{
    IReadOnlyList<FilterPreset> Presets(TableName table);

    TableFilter? DefaultFilter(TableName table);

    FilterPreset SavePreset(TableName table, FilterPreset preset);

    // Null when the preset is gone.
    string? RenamePreset(TableName table, Guid id, string name);

    bool DeletePreset(TableName table, Guid id);

    void SetDefaultFilter(TableName table, TableFilter? filter);
}

// Each table's saved filter presets and default filter on this device, stored in the core's versioned file.
public sealed class FilterPresetMemory : ITableMemory, IDisposable
{
    private readonly FilterPresetFile _file;

    public FilterPresetMemory(FilterPresetFile file)
    {
        ArgumentNullException.ThrowIfNull(file);
        _file = file;
    }

    public ITableFilterPresets For(string connection, string? database) => For(() => connection, database);

    public ITableFilterPresets For(Func<string> connection, string? database) => new Scope(this, connection, database);

    public IReadOnlyList<FilterPreset> Presets(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        return _file.Presets(ScopeOf(connection, database), table.Schema, table.Name);
    }

    public TableFilter? DefaultFilter(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        return _file.DefaultFilter(ScopeOf(connection, database), table.Schema, table.Name);
    }

    public FilterPreset SavePreset(string connection, string? database, TableName table, FilterPreset preset)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(preset);
        return _file.SavePreset(ScopeOf(connection, database), table.Schema, table.Name, preset);
    }

    public string? RenamePreset(string connection, string? database, TableName table, Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(name);
        return _file.RenamePreset(ScopeOf(connection, database), table.Schema, table.Name, id, name);
    }

    public bool DeletePreset(string connection, string? database, TableName table, Guid id)
    {
        ArgumentNullException.ThrowIfNull(table);
        return _file.DeletePreset(ScopeOf(connection, database), table.Schema, table.Name, id);
    }

    public void SetDefaultFilter(string connection, string? database, TableName table, TableFilter? filter)
    {
        ArgumentNullException.ThrowIfNull(table);
        _file.SetDefaultFilter(ScopeOf(connection, database), table.Schema, table.Name, filter);
    }

    // A dropped table's presets go with it, so a table made again under its name starts without them.
    public void ForgetTable(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        Written(() => _file.ForgetTable(ScopeOf(connection, database), table.Schema, table.Name));
    }

    public void ForgetSchema(string connection, string? database, string schema)
    {
        ArgumentNullException.ThrowIfNull(schema);
        Written(() => _file.ForgetSchema(ScopeOf(connection, database), schema));
    }

    public void ForgetDatabase(string connection, string database)
    {
        ArgumentNullException.ThrowIfNull(database);
        Written(() => _file.ForgetScopes(ScopeOf(connection, database)));
    }

    public IReadOnlyList<string> Connections() => TableMemoryKey.Connections(_file.Scopes());

    // Each connection's presets in every one of its databases.
    public bool ForgetConnections(IReadOnlyCollection<string> connections)
    {
        ArgumentNullException.ThrowIfNull(connections);
        var all = true;
        foreach (var connection in connections)
        {
            all &= Written(() => _file.ForgetScopes(TableMemoryKey.Part(connection) + "."));
        }

        return all;
    }

    public void CarryConnection(string before, string after, bool keep) =>
        Written(() => _file.CarryScopes(TableMemoryKey.Part(before) + ".", TableMemoryKey.Part(after) + ".", keep));

    public IReadOnlyList<string?> SchemasWithPresets(string connection, string? database) =>
        _file.Schemas(ScopeOf(connection, database));

    public void Dispose() => _file.Dispose();

    private static string ScopeOf(string connection, string? database) =>
        TableMemoryKey.Part(connection) + "." + TableMemoryKey.Part(database) + ".";

    // Nobody asked for this write, and the next one tries again.
    private static bool Written(Action write)
    {
        try
        {
            write();
            return true;
        }
        catch (TableProException)
        {
            return false;
        }
    }

    private sealed class Scope(FilterPresetMemory memory, Func<string> connection, string? database) : ITableFilterPresets
    {
        public IReadOnlyList<FilterPreset> Presets(TableName table) => memory.Presets(connection(), database, table);

        public TableFilter? DefaultFilter(TableName table) => memory.DefaultFilter(connection(), database, table);

        public FilterPreset SavePreset(TableName table, FilterPreset preset) =>
            memory.SavePreset(connection(), database, table, preset);

        public string? RenamePreset(TableName table, Guid id, string name) =>
            memory.RenamePreset(connection(), database, table, id, name);

        public bool DeletePreset(TableName table, Guid id) => memory.DeletePreset(connection(), database, table, id);

        public void SetDefaultFilter(TableName table, TableFilter? filter) =>
            memory.SetDefaultFilter(connection(), database, table, filter);
    }
}
