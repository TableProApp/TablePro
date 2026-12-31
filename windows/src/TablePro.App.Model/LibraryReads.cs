using TablePro.Interop;

namespace TablePro.App.Model;

// Which read of the library the Connections page may show. Each read takes the project active when it starts.
public sealed class LibraryReads
{
    private int _started;
    private int _shown;

    public int Start() => ++_started;

    // False for a read a later one overtook: its snapshot is older, or of a project the user has left.
    public bool Show(int read)
    {
        if (read != _started)
        {
            return false;
        }

        _shown = read;
        return true;
    }

    // Whether two snapshots show the same rows. A record compares its lists by reference.
    public static bool Same(LibrarySnapshot one, LibrarySnapshot other)
    {
        ArgumentNullException.ThrowIfNull(one);
        ArgumentNullException.ThrowIfNull(other);
        return one.Scope == other.Scope
            && one.Connections.Count == other.Connections.Count
            && one.Connections.Zip(other.Connections).All(pair => Same(pair.First, pair.Second))
            && one.Groups.SequenceEqual(other.Groups)
            && one.Favorites.SequenceEqual(other.Favorites)
            && one.Recent.SequenceEqual(other.Recent)
            && one.Tags.SequenceEqual(other.Tags)
            && one.Projects.SequenceEqual(other.Projects);
    }

    private static bool Same(SavedConnection one, SavedConnection other) =>
        one with { Tags = [], Ssh = null } == other with { Tags = [], Ssh = null }
        && one.Tags.SequenceEqual(other.Tags)
        && Same(one.Ssh, other.Ssh);

    private static bool Same(SshSettings? one, SshSettings? other) => one is null || other is null
        ? one is null && other is null
        : one with { JumpHosts = [] } == other with { JumpHosts = [] } && one.JumpHosts.SequenceEqual(other.JumpHosts);

    // A read still out started before the scope changed, so the list is kept only when it is settled and of that scope.
    public bool ScopeNeedsRead(ScopedSet shown, ScopedSet now)
    {
        ArgumentNullException.ThrowIfNull(shown);
        ArgumentNullException.ThrowIfNull(now);
        return !shown.Matches(now) || _shown != _started;
    }
}
