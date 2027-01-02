using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Every call reads or writes connections.json, so a list the app shows is rebuilt from a snapshot after each change.
public sealed class ConnectionLibrary : IDisposable
{
    private readonly Native.ConnectionLibrary _library;

    internal ConnectionLibrary(Native.ConnectionLibrary library)
    {
        _library = library;
    }

    // The whole library, which a reader by id uses whatever project the app shows.
    public async Task<LibrarySnapshot> GetSnapshotAsync()
    {
        var snapshot = await CoreCall.RunAsync(() => _library.Snapshot()).ConfigureAwait(false);
        return Mapping.Snapshot(snapshot);
    }

    // What one project shows, with its own Recent. Null, and an id no project holds, give the whole library.
    public async Task<LibrarySnapshot> GetSnapshotAsync(Guid? projectId)
    {
        var snapshot = await CoreCall.RunAsync(() => _library.SnapshotIn(projectId?.ToString())).ConfigureAwait(false);
        return Mapping.Snapshot(snapshot);
    }

    public async Task<SavedConnection> SaveAsync(SavedConnection connection, ConnectionSecrets secrets)
    {
        ArgumentNullException.ThrowIfNull(connection);
        ArgumentNullException.ThrowIfNull(secrets);
        var record = Mapping.Record(connection);
        var typed = Mapping.Secrets(secrets);
        var saved = await CoreCall.RunAsync(() => _library.Save(record, typed)).ConfigureAwait(false);
        return Mapping.Connection(saved);
    }

    // The choice alone, so an edit saved at the same moment stays. Null once the connection opens another file.
    public async Task<SavedConnection?> AllowFileAccessAsync(Guid id, string file)
    {
        ArgumentNullException.ThrowIfNull(file);
        var saved = await CoreCall.RunAsync(() => _library.AllowFileAccess(id.ToString(), file)).ConfigureAwait(false);
        return saved is null ? null : Mapping.Connection(saved);
    }

    // Another one for each change of the library's file, whoever wrote it; null before it has one.
    public async Task<string?> GetDigestAsync() =>
        (await CoreCall.RunAsync(() => _library.LibraryContents()).ConfigureAwait(false)).Digest;

    public async Task<LibraryDeletions> GetDeletionsAsync()
    {
        var contents = await CoreCall.RunAsync(() => _library.LibraryContents()).ConfigureAwait(false);
        return new LibraryDeletions(
            [.. contents.DeletedElsewhere.Select(Guid.Parse)],
            contents.Connections.Select(record => record.Connection.Id).Concat(contents.Unreadable).Select(Guid.Parse).ToHashSet());
    }

    public Task ForgetDeletedElsewhereAsync(IReadOnlyList<Guid> ids)
    {
        ArgumentNullException.ThrowIfNull(ids);
        // No digest: Windows keeps no tag of the file.
        return CoreCall.RunAsync(() => _library.ForgetDeletedElsewhere([.. ids.Select(id => id.ToString())], null));
    }

    // The library's records of these connections, as a Team Library publish sends them; one the library no longer
    // holds is left out.
    internal async Task<Native.LibraryConnectionRecord[]> RecordsAsync(IReadOnlyCollection<Guid> ids)
    {
        var contents = await CoreCall.RunAsync(() => _library.LibraryContents()).ConfigureAwait(false);
        return
        [
            .. contents.Connections.Where(record =>
                Guid.TryParse(record.Connection.Id, out var id) && ids.Contains(id)),
        ];
    }

    public Task DeleteAsync(Guid id) => CoreCall.RunAsync(() => _library.Delete(id.ToString()));

    public Task SetFavoriteAsync(Guid id, bool favorite) =>
        CoreCall.RunAsync(() => _library.SetFavorite(id.ToString(), favorite));

    // Favourites already listed move, which is how a drag reorders them; to the end when before is null.
    public Task AddFavoritesAsync(IReadOnlyList<Guid> ids, Guid? before = null)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.AddFavorites(names, before?.ToString()));
    }

    public Task RemoveFavoritesAsync(IReadOnlyList<Guid> ids)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.RemoveFavorites(names));
    }

    public Task RenameAsync(Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.RunAsync(() => _library.RenameConnection(id.ToString(), name));
    }

    public async Task<ConnectionTag> CreateTagAsync(string name, string color)
    {
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(color);
        var tag = await CoreCall.RunAsync(() => _library.CreateTag(name, color)).ConfigureAwait(false);
        return new ConnectionTag(Guid.Parse(tag.Id), tag.Name, tag.Color);
    }

    // A rename or a new colour reaches every connection that carries the tag.
    // A null color leaves the tag with none.
    public Task UpdateTagAsync(Guid id, string name, string? color)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.RunAsync(() => _library.UpdateTag(id.ToString(), name, color));
    }

    public Task DeleteTagAsync(Guid id) => CoreCall.RunAsync(() => _library.DeleteTag(id.ToString()));

    public Task TagAsync(IReadOnlyList<Guid> ids, Guid tag, bool tagged)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.TagConnections(names, tag.ToString(), tagged));
    }

    // A connection kept here stops going to TablePro Sync; one let back in goes up with its next pass.
    public Task SetLocalOnlyAsync(IReadOnlyList<Guid> ids, bool localOnly)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.SetLocalOnly(names, localOnly));
    }

    // A top-level group is made in the project; a subgroup follows its top-level group.
    public async Task<ConnectionGroup> CreateGroupAsync(string name, Guid? parentId, Guid? projectId = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        var group = await CoreCall
            .RunAsync(() => _library.CreateGroup(name, parentId?.ToString(), projectId?.ToString()))
            .ConfigureAwait(false);
        return Mapping.Group(group);
    }

    // Last in the list. A name another project holds in any case throws storage.project_name_taken.
    public async Task<ConnectionProject> CreateProjectAsync(string name, string? color = null)
    {
        ArgumentNullException.ThrowIfNull(name);
        var project = await CoreCall.RunAsync(() => _library.CreateProject(name, color)).ConfigureAwait(false);
        return Mapping.Project(project);
    }

    public Task RenameProjectAsync(Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.RunAsync(() => _library.RenameProject(id.ToString(), name));
    }

    // A colour ConnectionColor names, such as "red"; null takes it off.
    public Task SetProjectColorAsync(Guid id, string? color) =>
        CoreCall.RunAsync(() => _library.SetProjectColor(id.ToString(), color));

    // Its groups and connections stay, in no project.
    public Task DeleteProjectAsync(Guid id) => CoreCall.RunAsync(() => _library.DeleteProject(id.ToString()));

    // Before the project named, or at the end.
    public Task MoveProjectsAsync(IReadOnlyList<Guid> ids, Guid? before = null)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.MoveProjects(names, before?.ToString()));
    }

    // Connections with no group, into the project or out of every one when it is null. A grouped one refuses the
    // whole move with storage.connection_grouped.
    public Task MoveToProjectAsync(IReadOnlyList<Guid> ids, Guid? projectId)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.MoveToProject(names, projectId?.ToString()));
    }

    // Top-level groups with everything in them; a subgroup refuses with storage.group_not_top_level.
    public Task MoveGroupsToProjectAsync(IReadOnlyList<Guid> ids, Guid? projectId)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.MoveGroupsToProject(names, projectId?.ToString()));
    }

    public Task RenameGroupAsync(Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.RunAsync(() => _library.RenameGroup(id.ToString(), name));
    }

    // A colour ConnectionColor names, such as "red"; null takes it off.
    public Task SetGroupColorAsync(Guid id, string? color) =>
        CoreCall.RunAsync(() => _library.SetGroupColor(id.ToString(), color));

    // The group's subgroups go with it, and its connections move to the top level.
    public Task DeleteGroupAsync(Guid id) => CoreCall.RunAsync(() => _library.DeleteGroup(id.ToString()));

    // Into the group, or the top level when it is null, before the connection named, or at the end.
    public Task MoveToGroupAsync(IReadOnlyList<Guid> ids, Guid? groupId, Guid? before = null)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.MoveToGroup(names, groupId?.ToString(), before?.ToString()));
    }

    // Under the parent, or the top level when it is null, before the group named, or at the end.
    public Task MoveGroupsAsync(IReadOnlyList<Guid> ids, Guid? parentId, Guid? before = null)
    {
        var names = Names(ids);
        return CoreCall.RunAsync(() => _library.MoveGroups(names, parentId?.ToString(), before?.ToString()));
    }

    // A TablePro connections file. It carries no passwords. A project the file names wins; a new entry it files
    // under none lands in projectId.
    public async Task<ImportSummary> ImportAsync(string path, Guid? projectId = null)
    {
        ArgumentNullException.ThrowIfNull(path);
        Utf8Text.RequirePath(path);
        var summary = await CoreCall.RunAsync(() => _library.ImportFile(path, projectId?.ToString()))
            .ConfigureAwait(false);
        return new ImportSummary(
            checked((int)summary.Added),
            checked((int)summary.Updated),
            [.. summary.ConnectionIds.Select(Guid.Parse)]);
    }

    // A copy under a new id right after the original, with every secret the original keeps; it is no favourite.
    public async Task<SavedConnection> DuplicateAsync(Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        var copy = await CoreCall.RunAsync(() => _library.Duplicate(id.ToString(), name)).ConfigureAwait(false);
        return Mapping.Connection(copy);
    }

    // Every connection, group, tag and project, or what one project shows, and no password, in a file that appears
    // at path only once whole.
    public async Task<int> ExportAsync(string path, Guid? projectId = null)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        var count = await CoreCall.RunAsync(() => _library.ExportFile(path, projectId?.ToString()))
            .ConfigureAwait(false);
        return checked((int)count);
    }

    public void Dispose() => _library.Dispose();

    private static string[] Names(IReadOnlyList<Guid> ids)
    {
        ArgumentNullException.ThrowIfNull(ids);
        return [.. ids.Select(id => id.ToString())];
    }
}

// Listed: the connections a pull deleted because another device did, until ForgetDeletedElsewhereAsync names them.
// Held: the ones the library has, those this version can't read included.
public sealed record LibraryDeletions(IReadOnlyList<Guid> Listed, IReadOnlySet<Guid> Held)
{
    // A connection on both lists is here, so nothing of it goes.
    public IReadOnlyList<Guid> DeletedElsewhere { get; } = [.. Listed.Where(id => !Held.Contains(id))];
}
