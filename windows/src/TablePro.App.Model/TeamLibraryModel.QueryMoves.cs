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

    private Task _reading = Task.CompletedTask;
    private Task? _checkingAgain;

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

    // Edited, filed elsewhere or deleted: not while a move has the item, nor in a team this person only reads.
    public bool CanChange(QueryRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        return row.Key is { } key && Moves.CanMove(key, row.Place) && (row.Place.TeamId is not { } team || CanEdit(team));
    }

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

    // Whether the team has the last save of the query, as far as the library could be read.
    public bool IsSent(string teamId, string id) => LoadFailure is null && UnsentQuery(teamId, id) is null;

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

    public async Task<IReadOnlyList<TeamItemRef>> CopyToMyQueriesAsync(
        TeamDestination destination,
        IReadOnlyList<TeamItemRef> items)
    {
        ArgumentNullException.ThrowIfNull(destination);
        var copies = await OnQueriesAsync(
            destination,
            (calls, owner) => calls.CopyTeamItemsToMyQueriesAsync(owner, destination.TeamId, items)).ConfigureAwait(true);
        Changed?.Invoke(this, EventArgs.Empty);
        return copies;
    }

    // What the next save was opened from. The library shows a refused text like a saved one, so after a refusal that text
    // is the base, or the person would meet their own as someone else's.
    public TeamQueryEdit Opened(string teamId, TeamQueryEdit opened)
    {
        ArgumentNullException.ThrowIfNull(opened);
        return UnsentQuery(teamId, opened.Id) is { State: UnsentTeamEditState.Refused } && Query(teamId, opened.Id) is { } shown
            ? TeamQueryOrigin.Of(shown).Edit()
            : opened;
    }

    // What a bar over the list still has to say: a wait ends once the move did, whatever ended it.
    public QueryMoveNotice? Still(QueryMoveNotice? notice) =>
        notice is { Kind: QueryMoveNoticeKind.Waits, Moved: { } moved } && !moved.Items.Any(item => IsWaiting(item.Key, moved))
            ? null
            : notice;

    // The core doesn't list a move whose copy hasn't landed, so where the item is tells whether one is still to come.
    private bool IsWaiting(QueryItemKey item, QueryMoveRequest move)
    {
        if (_moves.FirstOrDefault(each => QueryItemKey.Of(each.Item) == item && each.From == move.From && each.To == move.To)
            is { } listed)
        {
            return listed.State is QueryMoveState.Waiting or QueryMoveState.Blocked;
        }

        return move.From.TeamId is { } from ? Has(from, item) : move.To.TeamId is { } to && !Has(to, item);
    }

    private bool Has(string teamId, QueryItemKey item) => Team(teamId) is { } team && (item.Kind == TeamItemKind.Folder
        ? team.Folders.Any(folder => new QueryItemKey(item.Kind, folder.Id) == item)
        : team.Queries.Any(query => new QueryItemKey(item.Kind, query.Id) == item));

    // Edit gives the query as the person last read or saved it, so their own last save is no one else's change, and as it
    // is now. It's asked once the library is known to take changes, whose read can have brought either; null when nothing
    // is left to save.
    public async Task<TeamSaveOutcome> SaveQueryAsync(
        string teamId,
        Func<(TeamQueryEdit Opened, TeamQueryEdit Edited)?> edit)
    {
        ArgumentNullException.ThrowIfNull(edit);
        if (SaveProblem(teamId) is not null)
        {
            await CheckAgainAsync().ConfigureAwait(true);
            if (SaveProblem(teamId) is { } problem)
            {
                return new TeamSaveOutcome.Failed(problem);
            }
        }

        if (edit() is not var (opened, edited))
        {
            return new TeamSaveOutcome.Saved();
        }

        var destination = Destination(teamId);
        TeamPublish publish;
        try
        {
            // One query per call: the core refuses the whole call for one that moved away, and names none.
            publish = await OnQueriesAsync(
                destination,
                (calls, owner) => calls.SaveTeamQueryAsync(owner, teamId, opened, edited)).ConfigureAwait(true);
            await ReadLatestAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            await ReadLatestAsync().ConfigureAwait(true);
            return error.Code switch
            {
                InConflict => new TeamSaveOutcome.Conflict(),
                _ when error.Code == KeyErrors.Cancelled.Code => new TeamSaveOutcome.Cancelled(),
                _ => new TeamSaveOutcome.Failed(error.Code),
            };
        }

        // Without the list of what is still to send, a conflict or a refusal would read as saved.
        if (LoadFailure is { } unknown)
        {
            return new TeamSaveOutcome.Failed(unknown.Code);
        }

        if (destination != Destination(teamId))
        {
            return new TeamSaveOutcome.Failed(NoOwner.Code);
        }

        // What an earlier save left in conflict or refused, the core plans nothing for and reports no edit.
        return UnsentQuery(teamId, edited.Id) switch
        {
            { State: UnsentTeamEditState.Conflict } => new TeamSaveOutcome.Conflict(),
            { State: UnsentTeamEditState.Refused } refused =>
                new TeamSaveOutcome.Failed(refused.Code ?? "sync.rejected"),
            { } => new TeamSaveOutcome.Saved(Waits: true, publish.Problem),
            null => new TeamSaveOutcome.Saved(),
        };
    }

    private string? SaveProblem(string teamId) => LoadFailure?.Code ?? WriteProblem(teamId);

    // Saves of several tabs that can't go up wait for one read together.
    private async Task CheckAgainAsync()
    {
        var checking = _checkingAgain ??= ReadLatestAsync();
        try
        {
            await checking.ConfigureAwait(true);
        }
        finally
        {
            if (ReferenceEquals(_checkingAgain, checking))
            {
                _checkingAgain = null;
            }
        }
    }

    // A read that a newer one overtook leaves its answer to that one.
    private async Task ReadLatestAsync()
    {
        await RefreshAsync().ConfigureAwait(true);
        while (_reading is { IsCompleted: false } newer)
        {
            await newer.ConfigureAwait(true);
        }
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
