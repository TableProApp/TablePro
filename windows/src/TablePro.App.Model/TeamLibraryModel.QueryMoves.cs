using TablePro.Interop;

namespace TablePro.App.Model;

// How a save of a team's query ended.
public abstract record TeamSaveOutcome
{
    private TeamSaveOutcome()
    {
    }

    // The team has it, or this computer sends it later while Waits says so, with the code of why where there is one.
    public sealed record Saved(bool Waits = false, string? Code = null) : TeamSaveOutcome;

    // Both sides changed it, which stays so until the person chooses.
    public sealed record Conflict : TeamSaveOutcome;

    public sealed record Failed(string Code) : TeamSaveOutcome;

    // The person closed the sign-in page the save asked for.
    public sealed record Cancelled : TeamSaveOutcome;
}

// Saved queries between My Queries and the teams, and a team's own query saved where it is (core ADR 0157).
public sealed partial class TeamLibraryModel
{
    public const string ItemGone = "sync.team_library.item_gone";
    public const string InConflict = "sync.team_library.in_conflict";
    public const string NotWritable = "sync.team_library.not_writable";
    public const string NotPulled = "sync.team_library.not_pulled";
    public const string PullOnly = "sync.team_library.pull_only";
    public const string UnknownTeam = "sync.team_library.unknown_team";

    private readonly HashSet<(QueryItemKey Item, QueryPlace Place)> _running = [];
    private IReadOnlyList<QueryMoveStatus> _moves = [];

    // The last of the calls that read or change this person's saved queries.
    private Task _queryWork = Task.CompletedTask;

    public QueryMoveList Moves => new(_moves, _running.ToHashSet());

    // The teams a move goes into or out of now. One that waits for a key or a person takes none, but an owner's first
    // move makes the first key.
    public IReadOnlyList<TeamView> MoveTeams =>
    [
        .. Teams.Where(team => CanEdit(team.TeamId) && TeamLibraryNotices.Of(team) is null
            or TeamLibraryNotice.NoTeamKeyOwner or TeamLibraryNotice.RotationDue
            or TeamLibraryNotice.ItemsWaiting or TeamLibraryNotice.ItemsWaitingOwner),
    ];

    public QueryMoveRules MoveRules => new(Moves, MoveTeams);

    public TeamQuery? Query(string teamId, string id) => Team(teamId)?.Queries
        .FirstOrDefault(query => string.Equals(query.Id, id, StringComparison.OrdinalIgnoreCase));

    // False while the team's plan takes no changes, whatever the person's role.
    public bool CanEdit(string teamId) => WriteProblem(teamId) is null;

    // The code of why this person can't change the team's library, null when they can.
    public string? WriteProblem(string teamId)
    {
        if (_shown is null)
        {
            return NoOwner.Code;
        }

        var status = Statuses.FirstOrDefault(each => each.TeamId == teamId);
        if (status?.Problem == TeamProblems.SeatRequired)
        {
            return TeamProblems.SeatRequired;
        }

        if (Team(teamId) is not { } team)
        {
            return _owner is null ? LoadFailure?.Code ?? NotPulled : UnknownTeam;
        }

        if (!team.CanWrite)
        {
            return team.Role is null ? NotPulled : NotWritable;
        }

        return status is { PullOnly: true } ? PullOnly : null;
    }

    // Whether the last save of the query is still held back, by a conflict or a refusal.
    public UnsentTeamEdit? Held(string teamId, string id) =>
        UnsentQuery(teamId, id) is { State: UnsentTeamEditState.Conflict or UnsentTeamEditState.Refused } held ? held : null;

    // Throws the core's error.
    public async Task<QueryMoveAnswer> MoveQueriesAsync(TeamDestination destination, QueryMoveRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        (QueryItemKey, QueryPlace)[] places =
            [.. request.Items.SelectMany(item => new[] { (item.Key, request.From), (item.Key, request.To) })];
        _running.UnionWith(places);
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            return await OnQueriesAsync(destination, async (calls, owner) =>
            {
                if (request.To.TeamId is { } team)
                {
                    await CreateFirstKeyAsync(calls, team).ConfigureAwait(true);
                }

                return await calls.MoveSavedQueriesAsync(
                    owner,
                    request.From,
                    request.To,
                    request.ToFolder,
                    [.. request.Items.Select(item => item.Item)]).ConfigureAwait(true);
            }).ConfigureAwait(true);
        }
        finally
        {
            _running.ExceptWith(places);
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    // True when both copies stay.
    public async Task<bool> AnswerMoveAsync(
        TeamDestination destination,
        QueryMoveStatus move,
        QueryMoveState.Differs? seen,
        QueryMoveKeep keep)
    {
        try
        {
            return await OnQueriesAsync(destination, (calls, owner) => calls.AnswerQueryMoveAsync(owner, move, seen, keep))
                .ConfigureAwait(true);
        }
        finally
        {
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    public async Task DismissMoveAsync(TeamDestination destination, QueryMoveStatus move)
    {
        try
        {
            await OnQueriesAsync(destination, async (calls, owner) =>
            {
                await calls.DismissQueryMoveAsync(owner, move).ConfigureAwait(true);
                return true;
            }).ConfigureAwait(true);
        }
        finally
        {
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    public async Task<int> CopyToMyQueriesAsync(TeamDestination destination, IReadOnlyList<TeamItemRef> items)
    {
        ArgumentNullException.ThrowIfNull(destination);
        var copies = await OnQueriesAsync(
            destination,
            (calls, owner) => calls.CopyTeamItemsToMyQueriesAsync(owner, destination.TeamId, items)).ConfigureAwait(true);
        Changed?.Invoke(this, EventArgs.Empty);
        return copies.Count;
    }

    // Opened is the query as the person last read or saved it, so their own last save is no one else's change.
    public async Task<TeamSaveOutcome> SaveQueryAsync(string teamId, TeamQueryEdit opened, TeamQueryEdit edited)
    {
        ArgumentNullException.ThrowIfNull(opened);
        ArgumentNullException.ThrowIfNull(edited);
        if (WriteProblem(teamId) is not null)
        {
            await RefreshAsync().ConfigureAwait(true);
            if (WriteProblem(teamId) is { } problem)
            {
                return new TeamSaveOutcome.Failed(problem);
            }
        }

        TeamPublish publish;
        try
        {
            var saved = await OnQueriesAsync(Destination(teamId), async (calls, owner) =>
            {
                // The core writes an item the team no longer has again, which would be a moved query's second copy.
                var item = new TeamItemRef(TeamItemKind.Query, edited.Id);
                return await calls.GetTeamItemAsync(owner, teamId, item).ConfigureAwait(true) is null
                    ? null
                    : await calls.SaveTeamQueryAsync(owner, teamId, opened, edited).ConfigureAwait(true);
            }).ConfigureAwait(true);
            await RefreshAsync().ConfigureAwait(true);
            if (saved is null)
            {
                // A team this computer can't open answers no item either.
                var held = Statuses.FirstOrDefault(status => status.TeamId == teamId)?.Problem;
                return new TeamSaveOutcome.Failed(TeamProblems.Holds(held) ? held! : ItemGone);
            }

            publish = saved;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            await RefreshAsync().ConfigureAwait(true);
            return error.Code switch
            {
                InConflict => new TeamSaveOutcome.Conflict(),
                _ when error.Code == KeyErrors.Cancelled.Code => new TeamSaveOutcome.Cancelled(),
                _ => new TeamSaveOutcome.Failed(error.Code),
            };
        }

        // What an earlier save left in conflict or refused, the core plans nothing for and reports no edit.
        return UnsentQuery(teamId, edited.Id) switch
        {
            { State: UnsentTeamEditState.Conflict } => new TeamSaveOutcome.Conflict(),
            { State: UnsentTeamEditState.Refused } refused =>
                new TeamSaveOutcome.Failed(refused.Code ?? "sync.rejected"),
            { } => new TeamSaveOutcome.Saved(Waits: true, publish.Problem),
            // The read after the save failed, so only the save's own counts tell.
            null when LoadFailure is not null && publish.Conflicts > 0 => new TeamSaveOutcome.Conflict(),
            null when LoadFailure is not null && publish.Unsent > 0 => new TeamSaveOutcome.Saved(Waits: true, publish.Problem),
            null => new TeamSaveOutcome.Saved(),
        };
    }

    private UnsentTeamEdit? UnsentQuery(string teamId, string id)
    {
        var key = new QueryItemKey(TeamItemKind.Query, id);
        return Unsent.FirstOrDefault(edit => edit.TeamId == teamId && QueryItemKey.Of(edit.Item) == key);
    }

    private Task<T> OnQueriesAsync<T>(TeamDestination destination, Func<ITeamCalls, TeamLibraryOwner, Task<T>> call)
    {
        ArgumentNullException.ThrowIfNull(destination);
        return OneAtATimeAsync(async () =>
        {
            var calls = await _calls().ConfigureAwait(true);
            return destination.Owner is { } owner && destination.Session is { } session && _session() == session
                ? await call(calls, owner).ConfigureAwait(true)
                : throw new TableProException(NoOwner);
        });
    }

    // A publish of everything never reads the saved queries while a move changes them.
    private async Task<T> OneAtATimeAsync<T>(Func<Task<T>> run)
    {
        var before = _queryWork;
        var done = new TaskCompletionSource();
        _queryWork = done.Task;
        try
        {
            await before.ConfigureAwait(true);
            return await run().ConfigureAwait(true);
        }
        finally
        {
            done.SetResult();
        }
    }
}
