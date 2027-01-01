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
public sealed class FilterPresetMemory : IDisposable
{
    private readonly FilterPresetFile _file;

    public FilterPresetMemory(FilterPresetFile file)
    {
        ArgumentNullException.ThrowIfNull(file);
        _file = file;
    }

    public ITableFilterPresets For(string connection, string? database) => new Scope(this, connection, database);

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
        var scope = ScopeOf(connection, database);
        Forget(() =>
        {
            _file.SetDefaultFilter(scope, table.Schema, table.Name, null);
            foreach (var preset in _file.Presets(scope, table.Schema, table.Name))
            {
                _file.DeletePreset(scope, table.Schema, table.Name, preset.Id);
            }
        });
    }

    public void ForgetSchema(string connection, string? database, string schema)
    {
        ArgumentNullException.ThrowIfNull(schema);
        Forget(() => _file.ForgetSchema(ScopeOf(connection, database), schema));
    }

    public void ForgetDatabase(string connection, string database)
    {
        ArgumentNullException.ThrowIfNull(database);
        Forget(() => _file.ForgetScopes(ScopeOf(connection, database)));
    }

    // A deleted connection's presets in each of its databases.
    public void ForgetConnection(string connection) =>
        Forget(() => _file.ForgetScopes(TableMemoryKey.Part(connection) + "."));

    public IReadOnlyList<string?> SchemasWithPresets(string connection, string? database) =>
        _file.Schemas(ScopeOf(connection, database));

    public void ForgetMissing(string connection, string? database, string? schema, IReadOnlySet<string> present)
    {
        ArgumentNullException.ThrowIfNull(present);
        Forget(() => _file.KeepTables(ScopeOf(connection, database), schema, [.. present]));
    }

    public void Dispose() => _file.Dispose();

    private static string ScopeOf(string connection, string? database) =>
        TableMemoryKey.Part(connection) + "." + TableMemoryKey.Part(database) + ".";

    // Nobody asked for this write, and the next one tries again.
    private static void Forget(Action forget)
    {
        try
        {
            forget();
        }
        catch (TableProException)
        {
        }
    }

    private sealed class Scope(FilterPresetMemory memory, string connection, string? database) : ITableFilterPresets
    {
        public IReadOnlyList<FilterPreset> Presets(TableName table) => memory.Presets(connection, database, table);

        public TableFilter? DefaultFilter(TableName table) => memory.DefaultFilter(connection, database, table);

        public FilterPreset SavePreset(TableName table, FilterPreset preset) =>
            memory.SavePreset(connection, database, table, preset);

        public string? RenamePreset(TableName table, Guid id, string name) =>
            memory.RenamePreset(connection, database, table, id, name);

        public bool DeletePreset(TableName table, Guid id) => memory.DeletePreset(connection, database, table, id);

        public void SetDefaultFilter(TableName table, TableFilter? filter) =>
            memory.SetDefaultFilter(connection, database, table, filter);
    }
}
