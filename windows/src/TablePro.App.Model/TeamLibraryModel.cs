using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using TablePro.Interop;

namespace TablePro.App.Model;

// A team's saved query and folder as the team library keeps them, with who last changed each.
public sealed record TeamQuery(
    string Team,
    string Id,
    string Name,
    string Sql,
    string? Keyword,
    string? FolderId,
    long SortOrder,
    string? UpdatedBy,
    DateTimeOffset? UpdatedAt,
    string? ConnectionId = null);

public sealed record TeamFolder(
    string Team,
    string Id,
    string Name,
    string? ParentId,
    long SortOrder,
    string? UpdatedBy,
    DateTimeOffset? UpdatedAt);

// One team as this account reads it, or one vault of a team that has several: Name is what the lists call it, and VaultOf
// the team it is a vault of, null for the first one. CanWrite is the role's, and a paused one takes no change whatever the
// role. SyncsPasswords is false while the team's password sync is off, so a publish carries no password.
public sealed record TeamView(
    string TeamId,
    string? Name,
    TeamRole? Role,
    bool CanWrite,
    IReadOnlyList<TeamFolder> Folders,
    IReadOnlyList<TeamQuery> Queries,
    IReadOnlyList<TeamConnectionRow> Connections,
    bool SyncsPasswords = true,
    TeamEncryption? Encryption = null,
    TeamAccess? Access = null,
    int UnreadableItems = 0,
    int WaitingItems = 0,
    string? VaultOf = null,
    bool Paused = false,
    string? TeamName = null)
{
    public bool TakesChanges => CanWrite && !Paused;
}

// A team as the person picked it, under the sign-in and Team Library owner shown then: a publish goes out only while
// that sign-in holds, and the core refuses it on another owner's engine.
public sealed record TeamDestination(string TeamId, string? Session, TeamLibraryOwner? Owner);

public abstract record TeamPublishOutcome
{
    private TeamPublishOutcome()
    {
    }

    // Items a publish of everything didn't send, since a move has them.
    public int LeftOut { get; init; }

    public sealed record Unchanged : TeamPublishOutcome
    {
        public static Unchanged Instance { get; } = new();
    }

    public sealed record Published(int Edits) : TeamPublishOutcome;

    // The team took the connections, and their passwords stayed on this computer for Reason's code.
    public sealed record PublishedWithoutPasswords(int Edits, string Reason) : TeamPublishOutcome;

    // Both sides changed these items, which wait for Keep mine or Keep theirs.
    public sealed record Conflicts(int Count) : TeamPublishOutcome;

    // Kept on this computer and sent once the team library answers again.
    public sealed record Queued(string? Code) : TeamPublishOutcome;

    // Kept on this computer until someone acts on Code, which TeamProblems.Holds names.
    public sealed record Waiting(string Code) : TeamPublishOutcome;

    // The team's library is empty and not encrypted, and this app starts no unencrypted one. Nothing was kept.
    public sealed record NeedsEncryption(bool CanTurnOn) : TeamPublishOutcome;

    public sealed record Failed(string Code) : TeamPublishOutcome;

    // Only the team's owner, admins and editors publish.
    public sealed record NotWritable : TeamPublishOutcome
    {
        public static NotWritable Instance { get; } = new();
    }

    // The vault has no key, which only its own page makes. Nothing was kept.
    public sealed record NoVaultKey : TeamPublishOutcome
    {
        public static NoVaultKey Instance { get; } = new();
    }

    // The person closed the sign-in page the team's first key asks for. Nothing was kept and nothing is said.
    public sealed record Cancelled : TeamPublishOutcome
    {
        public static Cancelled Instance { get; } = new();
    }

    // The sign-in the team was picked under has ended.
    public sealed record SignedOut : TeamPublishOutcome
    {
        public static SignedOut Instance { get; } = new();
    }
}

public static class TeamItems
{
    // The query fields /v2 keeps (tablepro-records, LIBRARY_QUERY); null for an item this build cannot read.
    public static TeamQuery? Query(string team, TeamItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (item.Kind != TeamItemKind.Query || Read(item.FieldsJson) is not { } fields)
        {
            return null;
        }

        return new TeamQuery(
            team,
            item.Id,
            Text(fields, "name") ?? string.Empty,
            Text(fields, "query") ?? string.Empty,
            Text(fields, "keyword"),
            Text(fields, "folder_client_id"),
            Number(fields, "sort_order"),
            item.UpdatedBy,
            item.UpdatedAt,
            Text(fields, "connection_client_id"));
    }

    public static TeamFolder? Folder(string team, TeamItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (item.Kind != TeamItemKind.Folder || Read(item.FieldsJson) is not { } fields)
        {
            return null;
        }

        return new TeamFolder(
            team,
            item.Id,
            Text(fields, "name") ?? string.Empty,
            Text(fields, "parent_client_id"),
            Number(fields, "sort_order"),
            item.UpdatedBy,
            item.UpdatedAt);
    }

    // Paused once the plan or the server's license takes no changes: what is there can still be read. With vaults the
    // names set the order, since a person looks for one by name.
    public static IReadOnlyList<TeamView> Views(
        IReadOnlyList<TeamLibraryTeam> teams,
        IReadOnlyList<TeamScopeStatus> statuses,
        bool allPaused = false)
    {
        ArgumentNullException.ThrowIfNull(teams);
        ArgumentNullException.ThrowIfNull(statuses);
        var names = TeamVaultNames.Of(teams);
        var paused = statuses.Where(status => status.PullOnly).Select(status => status.TeamId).ToHashSet(StringComparer.Ordinal);
        var views = teams.Select(team => View(team, names[team.TeamId], allPaused || paused.Contains(team.TeamId)));
        return TeamVaultNames.Any(teams)
            ? [.. views.OrderBy(view => view.Name, StringComparer.CurrentCultureIgnoreCase)
                .ThenBy(view => view.TeamId, StringComparer.Ordinal)]
            : [.. views];
    }

    private static TeamView View(TeamLibraryTeam team, string? name, bool paused) =>
        new(
            team.TeamId,
            name,
            team.Role,
            team.CanWrite,
            [.. team.Items.Select(item => Folder(team.TeamId, item)).OfType<TeamFolder>()
                .OrderBy(folder => folder.SortOrder)
                .ThenBy(folder => folder.Name, StringComparer.CurrentCultureIgnoreCase)],
            [.. team.Items.Select(item => Query(team.TeamId, item)).OfType<TeamQuery>()
                .OrderBy(query => query.SortOrder)
                .ThenBy(query => query.Name, StringComparer.CurrentCultureIgnoreCase)],
            TeamConnections.Rows(team, paused),
            team.SyncsPasswords,
            team.Encryption,
            team.Access,
            team.UnreadableItems,
            team.WaitingItems,
            team.VaultOf,
            paused,
            team.Name);

    // The engine names a record's kind by its wire name.
    public static string WireKind(TeamItemKind kind) => kind switch
    {
        TeamItemKind.Connection => "library_connection",
        TeamItemKind.Folder => "library_folder",
        _ => "library_query",
    };

    // The record a conflict and a writer share, case aside, as the team stores ids byte for byte and matches without case.
    public static string WriterKey(string scope, string kind, string id) =>
        scope + "\n" + kind + "\n" + id.ToLowerInvariant();

    // Every saved query and folder this computer holds but those on their way, as a publish sends them: ids in upper-case
    // UUID text.
    public static (IReadOnlyList<TeamFolderEdit> Folders, IReadOnlyList<TeamQueryEdit> Queries) Edits(
        SavedQueryContents contents,
        IReadOnlySet<QueryItemKey> leftOut)
    {
        ArgumentNullException.ThrowIfNull(contents);
        ArgumentNullException.ThrowIfNull(leftOut);
        bool Goes(TeamItemKind kind, Guid id) => !leftOut.Contains(new QueryItemKey(kind, Id(id)));
        return (
            [.. contents.Folders.Where(folder => Goes(TeamItemKind.Folder, folder.Id)).Select(folder => new TeamFolderEdit(
                Id(folder.Id),
                folder.Name,
                folder.ParentId is { } parent ? Id(parent) : null,
                folder.Order))],
            [.. contents.Queries.Where(query => Goes(TeamItemKind.Query, query.Id)).Select(query => new TeamQueryEdit(
                Id(query.Id),
                query.Name,
                query.Sql,
                string.IsNullOrEmpty(query.Keyword) ? null : query.Keyword,
                query.FolderId is { } folder ? Id(folder) : null,
                query.ConnectionId is { } connection ? Id(connection) : null,
                query.Order))]);
    }

    private static string Id(Guid id) => id.ToString().ToUpperInvariant();

    private static JsonElement? Read(string json)
    {
        try
        {
            using var document = JsonDocument.Parse(json);
            return document.RootElement.ValueKind == JsonValueKind.Object ? document.RootElement.Clone() : null;
        }
        catch (JsonException)
        {
            return null;
        }
    }

    private static string? Text(JsonElement fields, string key) =>
        fields.TryGetProperty(key, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString() : null;

    private static long Number(JsonElement fields, string key) =>
        fields.TryGetProperty(key, out var value) && value.ValueKind == JsonValueKind.Number && value.TryGetInt64(out var number)
            ? number
            : 0;
}

// Team Library on the core engine (core ADR 0054) for the sign-in in front: the teams and their saved queries, the
// edits the teams have not taken yet, and what both sides changed. Nothing of a sign-in shows once it ends, and a
// publish is bound to the sign-in shown when its team was picked. Everything runs on the UI thread.
public sealed partial class TeamLibraryModel
{
    private static readonly HashSet<string> Retryable = new(StringComparer.Ordinal)
    {
        "sync.network",
        "sync.server",
        "sync.rate_limited",
        "sync.restore_check_unavailable",
        "sync.idempotency_in_progress",
        "sync.use_dpop_nonce",
    };

    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly Func<string?> _session;
    private readonly StepUpRetry? _stepUp;
    private readonly Func<bool> _planEnded;
    private string? _shown;
    // The owner of what shows, read with it under the sign-in shown.
    private TeamLibraryOwner? _owner;
    // Each read and each change of sign-in takes the next, so an answer begun under an older one changes nothing.
    private int _generation;
    // The conflicts alone are read on a count of their own, so a conflicts-only read never drops a whole one; a whole
    // read counts here too, so an older conflicts-only read never lands over it.
    private int _conflictReads;
    // Each change of sign-in takes the next, so a choice still out when it ends changes nothing after.
    private int _epoch;

    public TeamLibraryModel(
        Func<Task<ITeamCalls>> calls,
        Func<string?> session,
        StepUpRetry? stepUp = null,
        Func<bool>? planEnded = null)
    {
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(session);
        _calls = calls;
        _session = session;
        _stepUp = stepUp;
        _planEnded = planEnded ?? (() => false);
        _shown = session();
    }

    public event EventHandler? Changed;

    // An engine with no sign-in names no owner, so nothing of Team Library is read or written through it.
    public static CoreError NoOwner { get; } =
        new("sync.signed_out", ["sync.signed_out"], "the engine names no Team Library owner", null, null);

    public IReadOnlyList<TeamView> Teams { get; private set; } = [];

    // The owner of what shows, which a choice the person makes on it is bound to.
    public TeamLibraryOwner? Owner => _owner;

    public IReadOnlyList<TeamScopeStatus> Statuses { get; private set; } = [];

    public IReadOnlyList<string> Scopes { get; private set; } = [];

    // Edits the teams have not taken yet: pending, in conflict, refused or waiting for a first pull.
    public IReadOnlyList<UnsentTeamEdit> Unsent { get; private set; } = [];

    public IReadOnlyList<TeamConflict> Conflicts { get; private set; } = [];

    public CoreError? LoadFailure { get; private set; }

    // The conflict a choice did not settle, and why.
    public (SyncRecord Record, CoreError Error)? ConflictFailure { get; private set; }

    public SyncRecord? Resolving { get; private set; }

    public bool IsPublishing { get; private set; }

    public IReadOnlyList<TeamView> WritableTeams => [.. Teams.Where(team => team.TakesChanges)];

    // Empty while no team has a second vault, and the lists and questions then say what they did before vaults.
    public IReadOnlyList<TeamVaultRow> Vaults => Teams.Any(team => team.VaultOf is not null)
        ? [.. Teams.Select(team => new TeamVaultRow(team.TeamId, team.Name ?? string.Empty, team.TakesChanges))]
        : [];

    public bool HasVaults => Vaults.Count > 0;

    public TeamView? Team(string teamId) => Teams.FirstOrDefault(team => team.TeamId == teamId);

    public string? TeamName(string teamId) => Team(teamId)?.Name;

    // Why the first team with edits not uploaded holds them, null when a later pass sends them.
    public string? UnsentProblem => Unsent
        .Select(edit => Statuses.FirstOrDefault(status => status.TeamId == edit.TeamId)?.Problem)
        .FirstOrDefault(TeamProblems.Holds);

    // Every team's connections, which the Connections page lists.
    public IReadOnlyList<TeamConnectionRow> Connections => [.. Teams.SelectMany(team => team.Connections)];

    public TeamConnectionRow? Connection(SessionTeamRow row) => Connections.FirstOrDefault(each => each.Is(row));

    // Taken when the person picks the team, before any confirmation waits.
    public TeamDestination Destination(string teamId) => new(teamId, _shown, _owner);

    // Who last changed the team's copy of a record a conflict names.
    public string? Writer(SyncRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);
        var key = TeamItems.WriterKey(record.Scope, record.Kind, record.RecordId);
        foreach (var team in Teams)
        {
            foreach (var connection in team.Connections)
            {
                if (TeamItems.WriterKey(team.TeamId, TeamItems.WireKind(TeamItemKind.Connection), connection.Id) == key)
                {
                    return connection.UpdatedBy;
                }
            }

            foreach (var query in team.Queries)
            {
                if (TeamItems.WriterKey(team.TeamId, TeamItems.WireKind(TeamItemKind.Query), query.Id) == key)
                {
                    return query.UpdatedBy;
                }
            }

            foreach (var folder in team.Folders)
            {
                if (TeamItems.WriterKey(team.TeamId, TeamItems.WireKind(TeamItemKind.Folder), folder.Id) == key)
                {
                    return folder.UpdatedBy;
                }
            }
        }

        return null;
    }

    // A failed read keeps what shows. Another sign-in clears it all first.
    public Task RefreshAsync() => _reading = ReadAsync();

    private async Task ReadAsync()
    {
        FollowSignIn();
        if (_shown is null)
        {
            return;
        }

        var generation = ++_generation;
        var read = ++_conflictReads;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            var owner = calls.Owner ?? throw new TableProException(NoOwner);
            var teams = await calls.GetTeamLibraryAsync(owner).ConfigureAwait(true);
            var statuses = await calls.GetTeamScopeStatusAsync(owner).ConfigureAwait(true);
            var unsent = await calls.GetUnsentTeamEditsAsync(owner).ConfigureAwait(true);
            var conflicts = await calls.GetConflictsAsync().ConfigureAwait(true);
            var moves = await calls.GetQueryMovesAsync(owner).ConfigureAwait(true);
            var histories = await HistoriesAsync(calls, teams).ConfigureAwait(true);
            var keptLiveTexts = await ReadKeptLiveTextsAsync(calls).ConfigureAwait(true);
            if (generation != _generation)
            {
                return;
            }

            _owner = owner;
            ShowTeams(TeamItems.Views(teams, statuses, _planEnded()));
            Statuses = statuses;
            Scopes = calls.Scopes;
            Unsent = unsent;
            _moves = moves;
            _histories = histories;
            KeptLiveTexts = keptLiveTexts;
            _liveVaults = [.. Teams.Select(team => team.TeamId).Where(vault => AllowsLiveEditing(calls, vault))];
            LoadFailure = null;
            if (read == _conflictReads)
            {
                ShowConflicts(conflicts);
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation == _generation)
            {
                LoadFailure = error;
            }
        }

        if (generation == _generation)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // Personal conflicts need no Team Library, only a sign-in: TablePro Sync chosen again after Off can open some (core
    // ADR 0104).
    public async Task RefreshConflictsAsync()
    {
        FollowSignIn();
        if (_shown is null)
        {
            return;
        }

        var read = ++_conflictReads;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            var conflicts = await calls.GetConflictsAsync().ConfigureAwait(true);
            if (read == _conflictReads)
            {
                ShowConflicts(conflicts);
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // A failed read keeps what shows.
        }

        if (read == _conflictReads)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    private void ShowConflicts(IReadOnlyList<TeamConflict> conflicts)
    {
        Conflicts = conflicts;
        if (ConflictFailure is { } failure && !conflicts.Any(conflict => conflict.Record == failure.Record))
        {
            ConflictFailure = null;
        }
    }

    // Every saved query and folder this computer holds: the core removes what this computer published and no longer
    // holds. Read gives them once the team's keys exist and no move runs, and after the moves are listed, or one that
    // ended meanwhile would go up as a second copy.
    public Task<TeamPublishOutcome> PublishSavedQueriesAsync(
        TeamDestination destination,
        Func<Task<SavedQueryContents>> read)
    {
        ArgumentNullException.ThrowIfNull(read);
        return PublishAsync(destination, (calls, owner) => OneAtATimeAsync(async () =>
        {
            var leftOut = QueryMoveList.LeftOutOfPublish(await calls.GetQueryMovesAsync(owner).ConfigureAwait(true));
            var contents = await read().ConfigureAwait(true);
            var (folders, queries) = TeamItems.Edits(contents, leftOut);
            var publish = await calls.PublishTeamSavedQueriesAsync(owner, destination.TeamId, folders, queries)
                .ConfigureAwait(true);
            var stayed = contents.Folders.Select(folder => new TeamItemRef(TeamItemKind.Folder, folder.Id.ToString()))
                .Concat(contents.Queries.Select(query => new TeamItemRef(TeamItemKind.Query, query.Id.ToString())))
                .Where(item => leftOut.Contains(QueryItemKey.Of(item)));
            return publish with { LeftOut = [.. stayed.Concat(publish.LeftOut ?? []).DistinctBy(QueryItemKey.Of)] };
        }));
    }

    // The saved connections named: the core seals the passwords they sign in with for the team.
    public Task<TeamPublishOutcome> PublishConnectionsAsync(TeamDestination destination, IReadOnlyList<Guid> connections) =>
        PublishAsync(destination, (calls, owner) =>
            calls.PublishTeamConnectionsAsync(owner, destination.TeamId, connections));

    // An edit of the team's copy, which this computer never saves. Changes names only the secrets the person set or
    // cleared; the team keeps every other.
    public Task<TeamPublishOutcome> PublishConnectionEditAsync(
        TeamDestination destination,
        TeamConnectionRow row,
        SavedConnection edited,
        IReadOnlyList<TeamSecretChange> changes)
    {
        ArgumentNullException.ThrowIfNull(row);
        return PublishAsync(destination, (calls, owner) =>
            calls.PublishTeamConnectionEditAsync(owner, row.Team, row.Copy, edited, changes));
    }

    // What the team keeps for the row, opened for where the team's copy points now. Null when Team Library could not be
    // read, or when the team's copy no longer signs in where row does, so a password never goes to a server it was not
    // sealed for.
    public async Task<ConnectionSecrets?> SecretsAsync(TeamConnectionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        var shown = _shown;
        if (shown is null || _owner is not { } owner)
        {
            return null;
        }

        try
        {
            var calls = await _calls().ConfigureAwait(true);
            var secrets = await calls.GetTeamConnectionSecretsAsync(owner, row.Team, row.Id).ConfigureAwait(true);
            var teams = await calls.GetTeamLibraryAsync(owner).ConfigureAwait(true);
            var held = teams.Where(team => team.TeamId == row.Team)
                .SelectMany(team => TeamConnections.Rows(team))
                .FirstOrDefault(each => string.Equals(each.Id, row.Id, StringComparison.OrdinalIgnoreCase));
            return shown == _shown && held is not null && TeamConnections.SignsInAlike(held, row) ? secrets : null;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            return null;
        }
    }

    public Task<TeamPublishOutcome> RemoveAsync(TeamDestination destination, IReadOnlyList<TeamItemRef> items) =>
        PublishAsync(destination, (calls, owner) => calls.RemoveTeamItemsAsync(owner, destination.TeamId, items));

    // Null discards every team's edits, refused and imported ones included. Owner is the one shown when the person
    // chose; once another shows, nothing is discarded. Null when it ran; else why not.
    public async Task<CoreError?> DiscardAsync(string? teamId, TeamLibraryOwner owner)
    {
        ArgumentNullException.ThrowIfNull(owner);
        if (owner != _owner)
        {
            return KeyErrors.Changed;
        }

        try
        {
            await (await _calls().ConfigureAwait(true)).DiscardTeamEditsAsync(owner, teamId).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return error;
        }

        await RefreshAsync().ConfigureAwait(true);
        return null;
    }

    // The choice carries the digest of the conflict shown: one a pull has replaced since is refused and the
    // replacement shown instead, so a choice never keeps a version the person did not see.
    public async Task ResolveAsync(TeamConflict conflict, ConflictChoice keep)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        if (Resolving is not null)
        {
            return;
        }

        var epoch = _epoch;
        Resolving = conflict.Record;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            if (epoch != _epoch)
            {
                return;
            }

            await calls.ResolveConflictAsync(conflict, keep).ConfigureAwait(true);
            if (ConflictFailure?.Record == conflict.Record)
            {
                ConflictFailure = null;
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            // Settled before the choice reached it: nothing to say.
            if (epoch == _epoch && error.Code != "sync.unknown")
            {
                ConflictFailure = (conflict.Record, error);
            }
        }
        finally
        {
            Resolving = null;
        }

        if (epoch != _epoch)
        {
            return;
        }

        // An owner shows once Team Library has been read; without one only the conflicts were.
        if (_owner is null)
        {
            await RefreshConflictsAsync().ConfigureAwait(true);
        }
        else
        {
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    // The sign-in ended or changed: nothing of the earlier one shows from here on.
    public void FollowSignIn()
    {
        var session = _session();
        if (session == _shown)
        {
            return;
        }

        _shown = session;
        _owner = null;
        _generation++;
        _conflictReads++;
        _epoch++;
        Teams = [];
        Statuses = [];
        Scopes = [];
        Unsent = [];
        Conflicts = [];
        _moves = [];
        _histories = [];
        LoadFailure = null;
        ConflictFailure = null;
        ForgetKept();
        ForgetLive();
        Changed?.Invoke(this, EventArgs.Empty);
    }

    public static string Name(UnsentTeamEdit edit)
    {
        ArgumentNullException.ThrowIfNull(edit);
        return string.IsNullOrEmpty(edit.Name) ? edit.Item.Id : edit.Name;
    }

    public static TeamPublishOutcome Outcome(TeamPublish publish)
    {
        ArgumentNullException.ThrowIfNull(publish);
        var outcome = Ended(publish);
        return publish.LeftOut is { Count: > 0 } left ? outcome with { LeftOut = left.Count } : outcome;
    }

    private static TeamPublishOutcome Ended(TeamPublish publish)
    {
        if (publish.Conflicts > 0)
        {
            return new TeamPublishOutcome.Conflicts(publish.Conflicts);
        }

        if (publish.Unsent > 0)
        {
            return publish.Problem switch
            {
                { } problem when TeamProblems.Holds(problem) => new TeamPublishOutcome.Waiting(problem),
                { } problem when !Retryable.Contains(problem) => new TeamPublishOutcome.Failed(problem),
                var problem => new TeamPublishOutcome.Queued(problem),
            };
        }

        // Before the count: a password changed alone counts no library edit when it stayed here.
        if (publish.SecretsLeftOut is { } reason)
        {
            return new TeamPublishOutcome.PublishedWithoutPasswords(publish.Edits, reason);
        }

        return publish.Edits == 0
            ? TeamPublishOutcome.Unchanged.Instance
            : new TeamPublishOutcome.Published(publish.Edits);
    }

    private async Task<TeamPublishOutcome> PublishAsync(
        TeamDestination destination,
        Func<ITeamCalls, TeamLibraryOwner, Task<TeamPublish>> call)
    {
        ArgumentNullException.ThrowIfNull(destination);
        if (destination.Session is null || destination.Session != _shown || _session() != destination.Session
            || destination.Owner is not { } owner)
        {
            return TeamPublishOutcome.SignedOut.Instance;
        }

        // The roles come from the engine's first read of the teams, which may not have answered yet.
        if (!Teams.Any(team => team.TeamId == destination.TeamId && team.CanWrite))
        {
            await RefreshAsync().ConfigureAwait(true);
            if (_shown != destination.Session)
            {
                return TeamPublishOutcome.SignedOut.Instance;
            }
        }

        if (!Teams.Any(team => team.TeamId == destination.TeamId && team.CanWrite))
        {
            return TeamPublishOutcome.NotWritable.Instance;
        }

        if (Team(destination.TeamId) is { VaultOf: not null, Access: TeamAccess.NoTeamKey })
        {
            return TeamPublishOutcome.NoVaultKey.Instance;
        }

        IsPublishing = true;
        Changed?.Invoke(this, EventArgs.Empty);
        TeamPublishOutcome outcome;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            if (_session() == destination.Session)
            {
                await CreateFirstKeyAsync(calls, destination.TeamId).ConfigureAwait(true);
            }

            outcome = _session() != destination.Session
                ? TeamPublishOutcome.SignedOut.Instance
                : Outcome(await call(calls, owner).ConfigureAwait(true));
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            outcome = error.Code switch
            {
                "sync.team_library.not_writable" => TeamPublishOutcome.NotWritable.Instance,
                TeamProblems.EncryptionOff => new TeamPublishOutcome.NeedsEncryption(false),
                _ when error.Code == KeyErrors.Cancelled.Code => TeamPublishOutcome.Cancelled.Instance,
                // Another account's engine took the call, or the sign-in changed under it.
                "sync.team_library.other_owner" or "sync.team_library.signed_in_changed" or "sync.changed" =>
                    TeamPublishOutcome.SignedOut.Instance,
                _ => new TeamPublishOutcome.Failed(error.Code),
            };
        }
        finally
        {
            IsPublishing = false;
        }

        await RefreshAsync().ConfigureAwait(true);
        // Read after the refresh, since the server may have opened encryption only since the last one.
        return outcome is TeamPublishOutcome.NeedsEncryption
            ? new TeamPublishOutcome.NeedsEncryption(Team(destination.TeamId) is
                { Role: TeamRole.Owner, Encryption.State:
                    TeamEncryptionState.Off or TeamEncryptionState.Sealing or TeamEncryptionState.Sealed })
            : outcome;
    }

    // An encrypted team with no key yet takes its first one from the owner's first publish (core ADR 0152, New teams).
    // A later vault's key is asked for on its own page, by whoever made the vault (core ADR 0160).
    public static bool CreatesFirstKey(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        return team is { Access: TeamAccess.NoTeamKey, Role: TeamRole.Owner, VaultOf: null };
    }

    private async Task CreateFirstKeyAsync(ITeamCalls calls, string teamId)
    {
        if (Team(teamId) is not { } team || !CreatesFirstKey(team))
        {
            return;
        }

        Task Create() => calls.CreateTeamKeysAsync(teamId);
        try
        {
            await (_stepUp is { } stepUp ? stepUp.RunAsync(Create) : Create()).ConfigureAwait(true);
        }
        catch (TableProException exception) when (TeamProblems.KeysExist(exception.Error))
        {
            // The publish takes the key the other computer made.
        }
    }
}

public enum TeamSignOutAnswer
{
    Upload,
    Discard,
    Cancel,
}

// What Sign Out asks about: the edits by name, null when they could not be listed with ListFailure's code, and the code
// of an upload that did not finish.
// AreLost: each of them is to a team or a vault this account lost.
public sealed record TeamSignOutQuestion(
    IReadOnlyList<string>? Names,
    string? UploadFailure,
    string? ListFailure = null,
    bool AreLost = false)
{
    // With this computer's sync data for the account unreadable, no upload can run (the macOS app's stateUnreadable).
    public bool CanUpload => Names is not null
        ? Names.Count > 0 && !AreLost
        : ListFailure is not ("sync.state.wrong_identity" or "sync.state.integrity");

    // Queries edited together whose last text never reached the others, null when they could not be listed. No upload
    // sends them: each goes out when its query is opened again.
    public int? LiveTexts { get; init; } = 0;
}

// Sign out's part for Team Library (the macOS app's TeamLibrary.signOut): edits the teams have not taken are listed
// first, to upload, discard or keep the sign-in for; once signed out, the account's Team Library data goes, verified.
public static class TeamSignOut
{
    // False when the person keeps the sign-in. Owner is the one read before the sign-out started, so nothing reaches
    // another account's library. Edits that could not be listed are asked about too, since discarding loses any there
    // are.
    public static async Task<bool> SettleUnsentAsync(
        ITeamCalls calls,
        TeamLibraryOwner owner,
        Func<TeamSignOutQuestion, Task<TeamSignOutAnswer>> ask)
    {
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(ask);
        string? failure = null;
        var uploaded = false;
        var looked = false;
        while (true)
        {
            IReadOnlyList<string>? names;
            string? unlisted = null;
            var lost = false;
            try
            {
                var edits = await calls.GetUnsentTeamEditsAsync(owner).ConfigureAwait(true);
                names = [.. edits.Select(TeamLibraryModel.Name)];
                lost = edits.Count > 0 && edits.All(TeamLibraryModel.IsLost);
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
            {
                names = null;
                unlisted = error.Code;
            }

            var liveTexts = await CountLiveTextsAsync(calls).ConfigureAwait(true);
            if (names is { Count: 0 } && liveTexts == 0)
            {
                return true;
            }

            // The account may be back in the team since the last pass. Offline, the list stands.
            if (lost && !uploaded && !looked)
            {
                looked = true;
                try
                {
                    await calls.SyncNowAsync().ConfigureAwait(true);
                }
                catch (Exception exception) when (KeyErrors.Of(exception) is not null)
                {
                }

                continue;
            }

            // An upload that went through but left edits behind says so.
            if (uploaded && !lost && failure is null && names is { Count: > 0 })
            {
                failure = "sync.team_library.not_pulled";
            }

            switch (await ask(new TeamSignOutQuestion(names, failure, unlisted, lost) { LiveTexts = liveTexts })
                .ConfigureAwait(true))
            {
                case TeamSignOutAnswer.Upload:
                    uploaded = true;
                    try
                    {
                        await calls.SyncNowAsync().ConfigureAwait(true);
                        failure = null;
                    }
                    catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
                    {
                        failure = error.Code;
                    }

                    break;
                case TeamSignOutAnswer.Discard:
                    // The delete after the sign-out takes them with the rest of the account's Team Library data.
                    return true;
                default:
                    return false;
            }
        }
    }

    private static async Task<int?> CountLiveTextsAsync(ITeamCalls calls)
    {
        try
        {
            return (await calls.GetUnsentLiveTextsAsync().ConfigureAwait(true)).Count;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            return null;
        }
    }

    // After the sign-out: null when the data is gone; else why it stays, which keeps Team Library off for the account.
    public static async Task<CoreError?> DeleteDataAsync(ITeamCalls calls, TeamLibraryOwner owner)
    {
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(owner);
        try
        {
            await calls.DeleteTeamLibraryDataAsync(owner).ConfigureAwait(true);
            return null;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return error;
        }
    }
}

// Sign out around the key erase, as the macOS app's AccountSettingsModel.signOut runs it. The account's service is
// leased first and every later step runs on it, so a service a resumed upload reopens meanwhile neither takes the key
// erase nor meets this one's state file. Edits not uploaded are asked about before the erase, also when they cannot be
// listed, and the delete after the sign-out runs only once the person was asked or nothing waits.
public sealed class TeamSignOutFlow : IDisposable
{
    private readonly Func<Task<SyncLease?>> _lease;
    private readonly Func<CoreError?> _openFailure;
    private readonly Func<Task<IKeyFlows>> _hostFlows;
    private readonly Func<bool> _isCurrent;
    private readonly bool _asksWhenUnlisted;
    private readonly Func<TeamSignOutQuestion, Task<TeamSignOutAnswer>> _ask;
    private readonly Func<CoreError, Task<KeysSignOutAnswer>> _askAfterKeysFailure;
    private SyncLease? _held;
    private TeamLibraryOwner? _owner;
    private bool _settled;

    // Why the edits could not be listed: the open's failure, or the code of the pass Upload started.
    private string? _unlisted;

    // AsksWhenUnlisted: the account has or had Team Library, so edits it cannot list may be waiting. OpenFailure says
    // why the service did not open when the lease is null.
    public TeamSignOutFlow(
        Func<Task<SyncLease?>> lease,
        Func<CoreError?> openFailure,
        Func<Task<IKeyFlows>> hostFlows,
        Func<bool> isCurrent,
        bool asksWhenUnlisted,
        Func<TeamSignOutQuestion, Task<TeamSignOutAnswer>> ask,
        Func<CoreError, Task<KeysSignOutAnswer>> askAfterKeysFailure)
    {
        ArgumentNullException.ThrowIfNull(lease);
        ArgumentNullException.ThrowIfNull(openFailure);
        ArgumentNullException.ThrowIfNull(hostFlows);
        ArgumentNullException.ThrowIfNull(isCurrent);
        ArgumentNullException.ThrowIfNull(ask);
        ArgumentNullException.ThrowIfNull(askAfterKeysFailure);
        _lease = lease;
        _openFailure = openFailure;
        _hostFlows = hostFlows;
        _isCurrent = isCurrent;
        _asksWhenUnlisted = asksWhenUnlisted;
        _ask = ask;
        _askAfterKeysFailure = askAfterKeysFailure;
    }

    // True when the sign-out goes on: the edits are settled and this computer's keys are erased.
    public async Task<bool> BeforeSignOutAsync()
    {
        _held = await _lease().ConfigureAwait(true);
        _owner = _held?.Team.Owner;
        _unlisted = Unlisted();
        while (_asksWhenUnlisted && _owner is null)
        {
            var answer = await _ask(new TeamSignOutQuestion(null, null, _unlisted)).ConfigureAwait(true);
            if (answer == TeamSignOutAnswer.Cancel || !_isCurrent())
            {
                return false;
            }

            if (answer == TeamSignOutAnswer.Discard)
            {
                _settled = true;
                break;
            }

            await StartAgainAsync().ConfigureAwait(true);
        }

        if (_held is { } held && _owner is { } owner && !_settled)
        {
            if (!await TeamSignOut.SettleUnsentAsync(held.Team, owner, _ask).ConfigureAwait(true))
            {
                return false;
            }

            _settled = true;
        }

        if (!_isCurrent() || !await KeysSignOut.RunAsync(KeyFlowsAsync, _isCurrent, _askAfterKeysFailure)
                .ConfigureAwait(true))
        {
            return false;
        }

        // The key erase may have started the service the first read could not reach.
        if (_owner is null)
        {
            _held ??= await _lease().ConfigureAwait(true);
            _owner = _held?.Team.Owner;
        }

        return _isCurrent();
    }

    // The owner whose Team Library data the delete after the sign-out took.
    public TeamLibraryOwner? Deleted { get; private set; }

    // After the sign-out: null when the account's Team Library data is gone or stays on purpose, since edits nobody was
    // asked about still wait; else why the delete failed, which keeps Team Library off for the account.
    public async Task<CoreError?> AfterSignOutAsync()
    {
        if (_held is not { } held || _owner is not { } owner)
        {
            return null;
        }

        if (!_settled)
        {
            try
            {
                if ((await held.Team.GetUnsentTeamEditsAsync(owner).ConfigureAwait(true)).Count > 0)
                {
                    return null;
                }
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is not null)
            {
                return null;
            }
        }

        var failure = await TeamSignOut.DeleteDataAsync(held.Team, owner).ConfigureAwait(true);
        if (failure is null)
        {
            Deleted = owner;
        }

        return failure;
    }

    public void Dispose()
    {
        _held?.Dispose();
        _held = null;
    }

    // Upload when the edits cannot be listed: the service opens again, or a pass starts its engine again first.
    private async Task StartAgainAsync()
    {
        _unlisted = null;
        if (_held is null)
        {
            _held = await _lease().ConfigureAwait(true);
            _unlisted = Unlisted();
        }
        else
        {
            try
            {
                await _held.Team.SyncNowAsync().ConfigureAwait(true);
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
            {
                // The owner read below says whether it started.
                _unlisted = error.Code;
            }
        }

        _owner = _held?.Team.Owner;
    }

    private Task<IKeyFlows> KeyFlowsAsync() => _held is { } held ? Task.FromResult(held.Keys) : _hostFlows();

    private string? Unlisted() => _held is { } held ? held.Problem : _openFailure()?.Code;
}

public enum TeamConflictCase
{
    // This computer deleted the item and the team changed it.
    ChangedAfterYouDeleted,

    // The team deleted the item and this computer changed it.
    DeletedFromTeam,

    // Both changed the same fields.
    BothChanged,
}

// A conflict's two sides as the sheet shows them; each side is the record's fields as JSON, null for a deletion.
public static class TeamConflicts
{
    public static TeamConflictCase Case(TeamConflict conflict)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        return conflict.Mine is null
            ? TeamConflictCase.ChangedAfterYouDeleted
            : conflict.Theirs is null ? TeamConflictCase.DeletedFromTeam : TeamConflictCase.BothChanged;
    }

    // A personal record this computer and the account's other devices both changed while its sync was off (core ADR
    // 0104), which the same sheet decides in the person's own words.
    public static bool Personal(TeamConflict conflict)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        return conflict.Record.Scope == "personal";
    }

    public static string TitleKey(TeamConflict conflict) =>
        (Personal(conflict) ? "PersonalConflictTitle_" : "TeamConflictTitle_") + Case(conflict);

    public static string MessageKey(TeamConflict conflict) =>
        (Personal(conflict) ? "PersonalConflictMessage_" : "TeamConflictMessage_") + Case(conflict);

    public static string TheirsKey(TeamConflict conflict) =>
        Personal(conflict) ? "PersonalConflictTheirs" : "TeamConflictTheirs";

    public static string? Name(TeamConflict conflict)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        return Value(conflict.Mine, "name") ?? Value(conflict.Theirs, "name");
    }

    // A team connection's members that name a server or URL, which a team member may have typed with a password in it.
    private static readonly string[] Destinations = ["host", "database", "sshConfig", "additionalFields"];

    // One field's value as the dialog shows it. A team connection's server or URL is named as the review page names it,
    // without userinfo, query or fragment, each side by the engine its own type names. Its driver fields stay JSON,
    // since this app has no words for the macOS drivers' fields, but each one that names a destination, and any URL
    // among them, is named the same way. A personal record shows the person's own values.
    public static string? Shown(TeamConflict conflict, string? side, string field, ApprovalLookup lookup)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        ArgumentNullException.ThrowIfNull(field);
        ArgumentNullException.ThrowIfNull(lookup);
        if (conflict.Record.Kind != "library_connection" || Element(side, field) is not { } value)
        {
            return Value(side, field);
        }

        var opensFile = Value(side, "type") is { } type && lookup.Engine(type) is { DefaultPort: null };
        var shown = (field, value.ValueKind) switch
        {
            ("host", JsonValueKind.String) => DestinationText.ShownHost(value.GetString() ?? string.Empty),
            ("database", JsonValueKind.String) when opensFile => DestinationText.ShownFile(value.GetString() ?? string.Empty),
            ("database", JsonValueKind.String) => DestinationText.ShownDatabase(value.GetString() ?? string.Empty),
            ("sshConfig", JsonValueKind.Object) => Json(value, (name, text) => name == "host" ? DestinationText.ShownHost(text) : text),
            ("additionalFields", JsonValueKind.Object) => Json(
                value,
                (name, text) => DestinationText.ShownField(name, text, lookup.NamesDestination)),
            _ => Value(side, field),
        };
        return shown is null ? null : SyncApprovalItems.Visible(shown, keepLineBreaks: true);
    }

    // The two versions read alike because they differ only in a part the dialog never shows, such as a URL's password.
    public static bool ChangedOutOfSight(TeamConflict conflict, string field, ApprovalLookup lookup)
    {
        ArgumentNullException.ThrowIfNull(conflict);
        ArgumentNullException.ThrowIfNull(field);
        return conflict.Mine is not null && conflict.Theirs is not null
            && conflict.Record.Kind == "library_connection" && Destinations.Contains(field)
            && string.Equals(
                Shown(conflict, conflict.Mine, field, lookup),
                Shown(conflict, conflict.Theirs, field, lookup),
                StringComparison.Ordinal)
            && !string.Equals(Value(conflict.Mine, field), Value(conflict.Theirs, field), StringComparison.Ordinal);
    }

    private static JsonElement? Element(string? json, string field)
    {
        if (json is null)
        {
            return null;
        }

        try
        {
            using var document = JsonDocument.Parse(json);
            return document.RootElement.ValueKind == JsonValueKind.Object
                && document.RootElement.TryGetProperty(field, out var value)
                && value.ValueKind is not (JsonValueKind.Null or JsonValueKind.Undefined)
                ? value.Clone()
                : null;
        }
        catch (JsonException)
        {
            return null;
        }
    }

    // The value's JSON with each string as `shown` names it, given the member that holds it.
    private static string Json(JsonElement value, Func<string?, string, string> shown)
    {
        using var buffer = new MemoryStream();
        using (var writer = new Utf8JsonWriter(buffer, new JsonWriterOptions { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping }))
        {
            Write(writer, value, null, shown);
        }

        return Encoding.UTF8.GetString(buffer.ToArray());
    }

    private static void Write(Utf8JsonWriter writer, JsonElement value, string? member, Func<string?, string, string> shown)
    {
        switch (value.ValueKind)
        {
            case JsonValueKind.Object:
                writer.WriteStartObject();
                foreach (var property in value.EnumerateObject())
                {
                    writer.WritePropertyName(property.Name);
                    Write(writer, property.Value, property.Name, shown);
                }

                writer.WriteEndObject();
                break;
            case JsonValueKind.Array:
                writer.WriteStartArray();
                foreach (var item in value.EnumerateArray())
                {
                    Write(writer, item, member, shown);
                }

                writer.WriteEndArray();
                break;
            case JsonValueKind.String:
                writer.WriteStringValue(shown(member, value.GetString() ?? string.Empty));
                break;
            default:
                value.WriteTo(writer);
                break;
        }
    }

    // One field's value as text: a string as it is, a number or a boolean as JSON writes it, an object or a list as its
    // JSON; null where the side holds none.
    public static string? Value(string? json, string field)
    {
        ArgumentNullException.ThrowIfNull(field);
        if (json is null)
        {
            return null;
        }

        try
        {
            using var document = JsonDocument.Parse(json);
            if (document.RootElement.ValueKind != JsonValueKind.Object
                || !document.RootElement.TryGetProperty(field, out var value))
            {
                return null;
            }

            return value.ValueKind switch
            {
                JsonValueKind.String => value.GetString(),
                JsonValueKind.Null or JsonValueKind.Undefined => null,
                _ => value.GetRawText(),
            };
        }
        catch (JsonException)
        {
            return null;
        }
    }
}
