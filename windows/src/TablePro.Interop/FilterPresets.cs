using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// One named filter preset stored per table.
public sealed record FilterPreset(Guid Id, string Name, TableFilter Filter, long CreatedAtMs);

// Each table's saved filter presets and optional default filter in one file on this device. A scope is the app's key
// for a connection and database. A file a newer TablePro wrote is never written over, and changes stay in memory.
public sealed class FilterPresetFile : IDisposable
{
    private readonly Native.FilterPresetStore _store;

    private FilterPresetFile(Native.FilterPresetStore store) => _store = store;

    public static FilterPresetFile Open(string path)
    {
        ArgumentNullException.ThrowIfNull(path);
        return new FilterPresetFile(CoreCall.Run(() => Native.FilterPresetStore.Open(path)));
    }

    public bool IsProtected => _store.IsProtected();

    public IReadOnlyList<FilterPreset> Presets(string scope, string? schema, string table)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        return [.. CoreCall.Run(() => _store.Presets(scope, schema, table)).Select(Mapping.Preset)];
    }

    public TableFilter? DefaultFilter(string scope, string? schema, string table)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        return CoreCall.Run(() => _store.DefaultFilter(scope, schema, table)) is { } filter
            ? Mapping.Filter(filter)
            : null;
    }

    public FilterPreset SavePreset(string scope, string? schema, string table, FilterPreset preset)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(preset);
        return Mapping.Preset(CoreCall.Run(() => _store.SavePreset(scope, schema, table, Mapping.Preset(preset))));
    }

    public string? RenamePreset(string scope, string? schema, string table, Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.Run(() => _store.RenamePreset(scope, schema, table, id.ToString("D"), name));
    }

    public bool DeletePreset(string scope, string? schema, string table, Guid id)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        return CoreCall.Run(() => _store.DeletePreset(scope, schema, table, id.ToString("D")));
    }

    public void SetDefaultFilter(string scope, string? schema, string table, TableFilter? filter)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        CoreCall.Run(() => _store.SetDefaultFilter(scope, schema, table, filter is null ? null : Mapping.Filter(filter)));
    }

    public void ForgetScopes(string prefix)
    {
        ArgumentNullException.ThrowIfNull(prefix);
        CoreCall.Run(() => _store.ForgetScopes(prefix));
    }

    public void ForgetSchema(string scope, string? schema)
    {
        ArgumentNullException.ThrowIfNull(scope);
        CoreCall.Run(() => _store.ForgetSchema(scope, schema));
    }

    public void KeepTables(string scope, string? schema, IReadOnlyList<string> tables)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(tables);
        CoreCall.Run(() => _store.KeepTables(scope, schema, [.. tables]));
    }

    public IReadOnlyList<string?> Schemas(string scope)
    {
        ArgumentNullException.ThrowIfNull(scope);
        return [.. CoreCall.Run(() => _store.Schemas(scope))];
    }

    public void Dispose() => _store.Dispose();
}
