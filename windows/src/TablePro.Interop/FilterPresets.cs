using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// One named filter preset stored per table.
public sealed record FilterPreset(Guid Id, string Name, TableFilter Filter, long CreatedAtMs);

// Each table's saved filter presets and optional default filter in one file on this device. A scope is the app's key
// for a connection and database. Saving, renaming, deleting and setting the default throw when the file can't take the
// change, as when a newer TablePro wrote it, and nothing of the change is kept.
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

    public IReadOnlyList<string> Scopes() => CoreCall.Run(() => _store.Scopes());

    // For a connection that goes on under another key: what the scopes that start with from hold goes under to, and
    // stays under from too when keep says so.
    public void CarryScopes(string from, string to, bool keep)
    {
        ArgumentNullException.ThrowIfNull(from);
        ArgumentNullException.ThrowIfNull(to);
        CoreCall.Run(() => _store.CarryScopes(from, to, keep));
    }

    public void ForgetSchema(string scope, string? schema)
    {
        ArgumentNullException.ThrowIfNull(scope);
        CoreCall.Run(() => _store.ForgetSchema(scope, schema));
    }

    public void ForgetTable(string scope, string? schema, string table)
    {
        ArgumentNullException.ThrowIfNull(scope);
        ArgumentNullException.ThrowIfNull(table);
        CoreCall.Run(() => _store.ForgetTable(scope, schema, table));
    }

    public IReadOnlyList<string?> Schemas(string scope)
    {
        ArgumentNullException.ThrowIfNull(scope);
        return [.. CoreCall.Run(() => _store.Schemas(scope))];
    }

    public void Dispose() => _store.Dispose();
}
