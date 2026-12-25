using TablePro.Interop;

namespace TablePro.App.Model;

// The database a workspace is in: the one its connection names, or, where the server's databases are the catalog's
// schemas, the one picked in the window.
public sealed class WorkspaceDatabase
{
    private DatabaseLayout? _layout;
    private string? _connected;

    // The one new query tabs run in, where databases are schemas; null for the connection's.
    public string? Default { get; private set; }

    // The one the server gave a connection saved with none, once a listing marked it.
    public string? Listed { get; private set; }

    public string? Own => _connected ?? Listed;

    public string? Current => (_layout == DatabaseLayout.AsSchemas ? Default : null) ?? Own;

    public void Connect(DatabaseLayout layout, string? database)
    {
        _layout = layout;
        _connected = database;
        Listed = null;
    }

    public void Disconnect()
    {
        _layout = null;
        _connected = null;
    }

    public void Restore(string? picked) => Default = picked;

    public void Learn(string? listed) => Listed = listed ?? Listed;

    public void Pick(string name) => Default = name == Own ? null : name;

    // A server can resolve the name the connection gave in another case.
    public bool Uses(string database) =>
        Same(database, Current) || Same(database, _connected) || Same(database, Listed);

    // True when the dropped database was the one picked, which new tabs can no longer run in.
    public bool Dropped(string database)
    {
        if (!string.Equals(Default, database, StringComparison.Ordinal))
        {
            return false;
        }

        Default = null;
        return true;
    }

    private static bool Same(string left, string? right) => string.Equals(left, right, StringComparison.OrdinalIgnoreCase);
}
