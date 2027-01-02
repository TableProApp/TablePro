using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// FolderId is null at the top level, and a folder the list does not hold reads as the top level too (core ADR 0052).
public sealed record SavedQuery(
    Guid Id,
    string Name,
    string Sql,
    string? Keyword,
    Guid? FolderId,
    long Order,
    DateTimeOffset UpdatedAt);

// ConnectionId is null for a folder shown in every connection.
public sealed record SavedQueryFolder(Guid Id, string Name, Guid? ParentId, long Order, Guid? ConnectionId = null);

public enum KeywordCheckKind
{
    Valid,
    HasWhitespace,
    Invalid,
    Taken,
    ShadowsSqlWord,
}

// What the macOS keyword field says as a keyword is typed; only ShadowsSqlWord still saves. Max is Invalid's length.
public readonly record struct KeywordCheck(KeywordCheckKind Kind, int Max = 0)
{
    public bool Refuses => Kind is KeywordCheckKind.HasWhitespace or KeywordCheckKind.Invalid or KeywordCheckKind.Taken;
}

// Read in one transaction, each list in its place's order.
public sealed record SavedQueryList(IReadOnlyList<SavedQuery> Queries, IReadOnlyList<SavedQueryFolder> Folders);

// Every saved query and folder the store holds, each with the connection it belongs to, null for one shown everywhere.
public sealed record StoredSavedQuery(
    Guid Id,
    string Name,
    string Sql,
    string? Keyword,
    Guid? ConnectionId,
    Guid? FolderId,
    long Order);

public sealed record StoredSavedQueryFolder(Guid Id, string Name, Guid? ConnectionId, Guid? ParentId, long Order);

public sealed record SavedQueryContents(
    IReadOnlyList<StoredSavedQuery> Queries,
    IReadOnlyList<StoredSavedQueryFolder> Folders);

// A connection's saved queries and their folders, kept in the saved queries' database (core ADRs 0017 and 0052). The list
// holds those with no connection too, which show in every connection.
public sealed class SavedQueries : IDisposable
{
    private readonly Native.SavedQueryStore _store;

    internal SavedQueries(Native.SavedQueryStore store)
    {
        _store = store;
    }

    internal Native.SavedQueryStore Store => _store;

    public async Task<SavedQueryList> GetAsync(Guid connectionId, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        // A read, so one the caller stopped waiting for is left to finish.
        var list = await CoreCall.RunAsync(() => _store.Snapshot(connectionId.ToString()))
            .WaitAsync(cancellationToken)
            .ConfigureAwait(false);
        return new SavedQueryList(
            [.. list.Queries.Select(query => new SavedQuery(
                Guid.Parse(query.Id),
                query.Name,
                query.Sql,
                query.Keyword,
                Id(query.FolderId),
                query.Order,
                DateTimeOffset.FromUnixTimeMilliseconds(query.UpdatedAtMs)))],
            [.. list.Folders.Select(folder => new SavedQueryFolder(
                Guid.Parse(folder.Id),
                folder.Name,
                Id(folder.ParentId),
                folder.Order,
                Id(folder.ConnectionId)))]);
    }

    // Every connection's, as a publish to a team sends them.
    public async Task<SavedQueryContents> GetAllAsync()
    {
        var contents = await CoreCall.RunAsync(() => _store.Contents()).ConfigureAwait(false);
        return new SavedQueryContents(
            [.. contents.Queries.Select(query => new StoredSavedQuery(
                Guid.Parse(query.Id),
                query.Name,
                query.Sql,
                query.Keyword,
                Id(query.ConnectionId),
                Id(query.FolderId),
                query.Order))],
            [.. contents.Folders.Select(folder => new StoredSavedQueryFolder(
                Guid.Parse(folder.Id),
                folder.Name,
                Id(folder.ConnectionId),
                Id(folder.ParentId),
                folder.Order))]);
    }

    // Null when the connection has a query of that name and replace is false; nothing is written then.
    public async Task<Guid?> SaveAsync(Guid connectionId, string connectionName, string name, string sql, bool replace)
    {
        ArgumentNullException.ThrowIfNull(connectionName);
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(sql);
        var draft = new Native.SavedQueryDraft(connectionId.ToString(), connectionName, name, sql);
        return Id(await CoreCall.RunAsync(() => _store.Save(draft, replace)).ConfigureAwait(false));
    }

    // One with no connection, which shows in every connection. The store settles a name that is taken.
    public async Task AddAsync(string name, string sql)
    {
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(sql);
        var now = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        var query = new Native.SavedQueryRecord(
            Guid.NewGuid().ToString(), name, sql, null, null, string.Empty, null, 0, now, now);
        _ = await CoreCall.RunAsync(() => _store.WriteRecords(new Native.SavedQueryRecordWrite([query], [], [], [])))
            .ConfigureAwait(false);
    }

    public Task RenameAsync(Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.RunAsync(() => _store.Rename(id.ToString(), name));
    }

    // By id, so an edit from a list read before a rename elsewhere still changes the query it showed.
    public Task SetSqlAsync(Guid id, string sql)
    {
        ArgumentNullException.ThrowIfNull(sql);
        return CoreCall.RunAsync(() => _store.SetSql(id.ToString(), sql));
    }

    // Null or blank clears it.
    public Task SetKeywordAsync(Guid id, string? keyword) =>
        CoreCall.RunAsync(() => _store.SetKeyword(id.ToString(), keyword));

    // For a field that checks as it is typed: keyword for a query of connectionId, the query excluding itself.
    public async Task<KeywordCheck> CheckKeywordAsync(string keyword, Guid connectionId, Guid? excluding)
    {
        ArgumentNullException.ThrowIfNull(keyword);
        var check = await CoreCall.RunAsync(
                () => _store.CheckKeyword(keyword, connectionId.ToString(), excluding?.ToString()))
            .ConfigureAwait(false);
        return check switch
        {
            Native.KeywordCheckTag.HasWhitespace => new KeywordCheck(KeywordCheckKind.HasWhitespace),
            Native.KeywordCheckTag.Invalid invalid => new KeywordCheck(KeywordCheckKind.Invalid, checked((int)invalid.Max)),
            Native.KeywordCheckTag.Taken => new KeywordCheck(KeywordCheckKind.Taken),
            Native.KeywordCheckTag.ShadowsSqlWord => new KeywordCheck(KeywordCheckKind.ShadowsSqlWord),
            _ => new KeywordCheck(KeywordCheckKind.Valid),
        };
    }

    // Into the folder, null for the top level, before the query named there or at the end.
    public Task MoveAsync(Guid id, Guid? folderId, Guid? before = null) =>
        CoreCall.RunAsync(() => _store.MoveQuery(id.ToString(), folderId?.ToString(), before?.ToString()));

    public Task DeleteAsync(Guid id) => CoreCall.RunAsync(() => _store.Delete(id.ToString()));

    public async Task<Guid> CreateFolderAsync(Guid connectionId, string name, Guid? parentId)
    {
        ArgumentNullException.ThrowIfNull(name);
        var id = await CoreCall.RunAsync(() => _store.CreateFolder(connectionId.ToString(), name, parentId?.ToString()))
            .ConfigureAwait(false);
        return Guid.Parse(id);
    }

    public Task RenameFolderAsync(Guid id, string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CoreCall.RunAsync(() => _store.RenameFolder(id.ToString(), name));
    }

    public Task MoveFolderAsync(Guid id, Guid? parentId) =>
        CoreCall.RunAsync(() => _store.MoveFolder(id.ToString(), parentId?.ToString()));

    // The folders inside go too, and every query they held moves to the top level.
    public Task DeleteFolderAsync(Guid id) => CoreCall.RunAsync(() => _store.DeleteFolder(id.ToString()));

    // Its queries, folders and favourite tables and databases, for a connection the user deleted.
    public async Task<long> DeleteForConnectionAsync(Guid connectionId)
    {
        var removed = await CoreCall.RunAsync(() => _store.DeleteForConnection(connectionId.ToString())).ConfigureAwait(false);
        return Mapping.Count(removed);
    }

    public void Dispose() => _store.Dispose();

    private static Guid? Id(string? id) => id is null ? null : Guid.Parse(id);
}
