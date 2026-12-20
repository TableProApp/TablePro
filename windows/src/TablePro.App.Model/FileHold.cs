using TablePro.Interop;

namespace TablePro.App.Model;

// How a connection holds its file. DuckDB opens a file one way for the whole app, so two that differ cannot share it.
public sealed record FileHold(string Path, bool AllowsFileAccess, bool IsReadOnly)
{
    public static FileHold Of(SavedConnection saved)
    {
        ArgumentNullException.ThrowIfNull(saved);
        return new FileHold(saved.Database, saved.AllowsFileAccess == true, saved.SafeMode == SafeMode.ReadOnly);
    }

    // The session says how it opened, which what is saved may have left behind since.
    public static FileHold? Of(DatabaseSession session)
    {
        ArgumentNullException.ThrowIfNull(session);
        return session.FilePath is { } path
            ? new FileHold(path, session.AllowsFileAccess, session.IsReadOnly)
            : null;
    }

    public bool IsAs(FileHold other) => IsOf(other) && OpensAs(other);

    public bool KeepsOut(FileHold other) => IsOf(other) && !OpensAs(other);

    public bool IsOf(FileHold other)
    {
        ArgumentNullException.ThrowIfNull(other);
        return string.Equals(Path, other.Path, StringComparison.OrdinalIgnoreCase);
    }

    private bool OpensAs(FileHold other) =>
        AllowsFileAccess == other.AllowsFileAccess && IsReadOnly == other.IsReadOnly;
}
