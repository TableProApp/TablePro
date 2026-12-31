using TablePro.Interop;

namespace TablePro.App.Model;

public enum QueryMoveNoticeKind
{
    KeptBoth,

    // On its way until Code no longer holds.
    Waits,

    // Out of a team, and shown with another connection than this pane's.
    MovedElsewhere,
    CopiedElsewhere,
}

// Moved is what a wait is for, which ends the notice once it arrived.
public sealed record QueryMoveNotice(QueryMoveNoticeKind Kind, string? Code = null, QueryMoveRequest? Moved = null);

// What moving saved queries asks and says, which its view words.
public interface IQueryMoveView
{
    // CreatesKeys: the move makes the team's first keys.
    Task<bool> ConfirmMoveAsync(QueryMoveRequest request, bool createsKeys);

    // Codes are each reason once. Count can be more than Names, which has those the app can still name.
    Task ShowRefusedAsync(IReadOnlyList<string> names, int count, IReadOnlyList<string> codes);

    // The last command did nothing for the code's reason.
    Task ShowFailedAsync(QueryMoveStatus? move, string code);

    // Null takes the last one away.
    void ShowNotice(QueryMoveNotice? notice);

    Task ShowStatusAsync(QueryMoveStatus move);

    // True for the button that cancels the move, or that stops trying when stops holds.
    Task<bool> AskCancelAsync(QueryMoveStatus move, bool stops);
}

// Every way of moving saved queries ends here: the question, the move, its undo, and what is said after. ConnectionId is
// the pane's: a query of another connection leaves its list as it comes out of a team.
public sealed class QueryMoveFlow
{
    private readonly TeamLibraryModel _library;
    private readonly IQueryMoveView _view;
    private readonly Guid _connectionId;
    private readonly Func<Task<SavedQueryContents>> _mine;
    private readonly Stack<(QueryMoveRequest Request, TeamDestination Destination)> _done = new();
    private readonly Stack<(QueryMoveRequest Request, TeamDestination Destination)> _undone = new();

    // Moves whose cancel here is still under way in the core. A new move of the item, or a cancel that ended, drops one.
    private readonly List<QueryMoveStatus> _canceled = [];

    public QueryMoveFlow(
        TeamLibraryModel library,
        IQueryMoveView view,
        Guid connectionId,
        Func<Task<SavedQueryContents>> mine)
    {
        ArgumentNullException.ThrowIfNull(library);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(mine);
        _library = library;
        _view = view;
        _connectionId = connectionId;
        _mine = mine;
    }

    public bool IsUndoing { get; private set; }

    // Where the move Undo takes back went, null when there is none.
    public QueryPlace? Undoable => Top(_done);

    public QueryPlace? Redoable => Top(_undone);

    // True when something moved or is on its way.
    public async Task<bool> MoveAsync(QueryMoveRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        if (Destination(request.TeamIds) is not { } destination)
        {
            return false;
        }

        try
        {
            request = await CountedAsync(request).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            await _view.ShowFailedAsync(null, exception.Error.Code).ConfigureAwait(true);
            return false;
        }

        var createsKeys = request.To.TeamId is { } team
            && _library.Team(team) is { Access: TeamAccess.NoTeamKey, Role: TeamRole.Owner };
        if (!await _view.ConfirmMoveAsync(request, createsKeys).ConfigureAwait(true)
            || (await RunAsync(request, destination).ConfigureAwait(true)).Moved is not { } moved)
        {
            return false;
        }

        _done.Push((moved, destination));
        _undone.Clear();
        return true;
    }

    public Task<bool> UndoAsync() => StepAsync(_done, _undone, undoes: true);

    public Task<bool> RedoAsync() => StepAsync(_undone, _done, undoes: false);

    public async Task CopyToMyQueriesAsync(QueryMoveSelection selection)
    {
        ArgumentNullException.ThrowIfNull(selection);
        if (selection.Place.TeamId is not { } team)
        {
            return;
        }

        try
        {
            var copies = await _library.CopyToMyQueriesAsync(
                _library.Destination(team),
                [.. selection.Items.Select(item => item.Item)]).ConfigureAwait(true);
            _view.ShowNotice(await AnyElsewhereAsync(copies).ConfigureAwait(true)
                ? new QueryMoveNotice(QueryMoveNoticeKind.CopiedElsewhere)
                : null);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            await FailAsync(null, error).ConfigureAwait(true);
        }
    }

    // A move that asks which copy to keep has a dialog of its own.
    public async Task ShowStatusAsync(QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        if (!move.CanCancel())
        {
            await _view.ShowStatusAsync(move).ConfigureAwait(true);
            await DismissAsync(move).ConfigureAwait(true);
            return;
        }

        _canceled.RemoveAll(canceled => _library.Moves.Find(canceled) is null);
        // Canceled once already and still blocked: all that is left is to leave both copies where they are.
        var stops = _canceled.Any(move.IsSameMove);
        if (!await _view.AskCancelAsync(move, stops).ConfigureAwait(true))
        {
            return;
        }

        if (stops)
        {
            _canceled.RemoveAll(move.IsSameMove);
            await DismissAsync(move).ConfigureAwait(true);
        }
        else
        {
            await CancelAsync(move).ConfigureAwait(true);
        }
    }

    public async Task CancelAsync(QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        _canceled.RemoveAll(move.IsSameMove);
        if (await AnsweredAsync(move, null, QueryMoveKeep.Source).ConfigureAwait(true) == true
            && _library.Moves.Find(move) is not null)
        {
            _canceled.Add(move);
        }
    }

    // False when either copy is another one by now, so the person has to look again.
    public async Task<bool> AnswerAsync(QueryMoveStatus move, QueryMoveState.Differs? seen, QueryMoveKeep keep) =>
        await AnsweredAsync(move, seen, keep).ConfigureAwait(true) is not null;

    // False for an answer that failed, null for one the copies overtook.
    private async Task<bool?> AnsweredAsync(QueryMoveStatus move, QueryMoveState.Differs? seen, QueryMoveKeep keep)
    {
        ArgumentNullException.ThrowIfNull(move);
        try
        {
            if (Destination(move) is { } destination)
            {
                var keptBoth = await _library.AnswerMoveAsync(destination, move, seen, keep).ConfigureAwait(true);
                _view.ShowNotice(keptBoth ? new QueryMoveNotice(QueryMoveNoticeKind.KeptBoth) : null);
            }

            return true;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (error.Code == KeyErrors.Changed.Code)
            {
                return null;
            }

            await FailAsync(move, error).ConfigureAwait(true);
            return false;
        }
    }

    private async Task DismissAsync(QueryMoveStatus move)
    {
        try
        {
            if (Destination(move) is { } destination)
            {
                await _library.DismissMoveAsync(destination, move).ConfigureAwait(true);
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            await FailAsync(move, error).ConfigureAwait(true);
        }
    }

    private async Task<bool> StepAsync(
        Stack<(QueryMoveRequest Request, TeamDestination Destination)> from,
        Stack<(QueryMoveRequest Request, TeamDestination Destination)> to,
        bool undoes)
    {
        if (IsUndoing || Top(from) is null)
        {
            return false;
        }

        IsUndoing = true;
        try
        {
            var (request, destination) = from.Pop();
            var stayed = new HashSet<QueryItemKey>();
            var over = new HashSet<QueryItemKey>();
            foreach (var part in undoes ? request.Undoing : [request])
            {
                var (moved, ended) = await RunAsync(await FiledAsync(part).ConfigureAwait(true), destination).ConfigureAwait(true);
                stayed.UnionWith(part.Items.Select(item => item.Key).Except(moved?.Items.Select(item => item.Key) ?? []));
                over.UnionWith(ended);
            }

            // What stayed can be taken back later, so the next step doesn't reach for an older move.
            var gone = request.Items.Select(item => item.Key).Where(key => !stayed.Contains(key) || over.Contains(key)).ToHashSet();
            if (request.Without(gone) is { } left)
            {
                from.Push((left, destination));
            }

            if (request.Without(stayed) is not { } back)
            {
                return false;
            }

            to.Push((back, destination));
            return true;
        }
        finally
        {
            IsUndoing = false;
        }
    }

    // The top level when the folder an item goes back to was deleted meanwhile.
    private async Task<QueryMoveRequest> FiledAsync(QueryMoveRequest request)
    {
        if (request.ToFolder is not { } id)
        {
            return request;
        }

        IEnumerable<string> folders;
        if (request.To.TeamId is { } team)
        {
            folders = _library.Team(team)?.Folders.Select(folder => folder.Id) ?? [id];
        }
        else
        {
            try
            {
                folders = (await _mine().ConfigureAwait(true)).Folders.Select(folder => folder.Id.ToString());
            }
            catch (TableProException)
            {
                // The move itself says what is wrong with the list.
                return request;
            }
        }

        return folders.Contains(id, StringComparer.OrdinalIgnoreCase) ? request : request with { ToFolder = null };
    }

    // Moved is what moved or is on its way, null when nothing did. Over is what another try can't move: it is gone, or in
    // both places by now.
    private async Task<(QueryMoveRequest? Moved, IReadOnlyList<QueryItemKey> Over)> RunAsync(
        QueryMoveRequest request,
        TeamDestination destination)
    {
        var items = request.Items.Select(item => item.Key).ToHashSet();
        _canceled.RemoveAll(canceled => items.Contains(QueryItemKey.Of(canceled.Item)));
        QueryMoveAnswer answer;
        try
        {
            answer = await _library.MoveQueriesAsync(destination, request).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (error.Code != KeyErrors.Cancelled.Code)
            {
                await _view.ShowRefusedAsync([.. request.Items.Select(item => item.Name)], request.Items.Count, [error.Code])
                    .ConfigureAwait(true);
            }

            return (null, []);
        }

        var refused = answer.Refused.Select(each => QueryItemKey.Of(each.Item)).ToHashSet();
        var keptBoth = answer.KeptBoth.Select(QueryItemKey.Of).ToHashSet();
        var moved = request.Without(refused)?.Without(keptBoth);
        _view.ShowNotice(answer switch
        {
            { KeptBoth.Count: > 0 } => new QueryMoveNotice(QueryMoveNoticeKind.KeptBoth),
            { Waiting: > 0, Problem: { } problem } => new QueryMoveNotice(QueryMoveNoticeKind.Waits, problem, moved),
            { Waiting: > 0 } => null,
            _ when moved is not null && request.To.IsMyQueries && ShowsElsewhere(moved) =>
                new QueryMoveNotice(QueryMoveNoticeKind.MovedElsewhere),
            _ => null,
        });
        if (answer.Refused.Count > 0)
        {
            var names = await NamesAsync(request).ConfigureAwait(true);
            await _view.ShowRefusedAsync(
                [.. refused.Select(key => names.GetValueOrDefault(key)).OfType<string>()],
                refused.Count,
                [.. answer.Refused.Select(each => each.Code).Distinct()]).ConfigureAwait(true);
        }

        return (
            moved,
            [
                .. keptBoth,
                .. answer.Refused.Where(each => each.Code == TeamLibraryModel.ItemGone).Select(each => QueryItemKey.Of(each.Item)),
            ]);
    }

    // The core also refuses single items inside a folder, which the request doesn't name.
    private async Task<Dictionary<QueryItemKey, string>> NamesAsync(QueryMoveRequest request)
    {
        var names = new Dictionary<QueryItemKey, string>();
        if (request.From.TeamId is { } id)
        {
            foreach (var folder in _library.Team(id)?.Folders ?? [])
            {
                names[new QueryItemKey(TeamItemKind.Folder, folder.Id)] = folder.Name;
            }

            foreach (var query in _library.Team(id)?.Queries ?? [])
            {
                names[new QueryItemKey(TeamItemKind.Query, query.Id)] = query.Name;
            }
        }
        else if (request.Items.Any(item => item.IsFolder))
        {
            try
            {
                var mine = await _mine().ConfigureAwait(true);
                foreach (var folder in mine.Folders)
                {
                    names[new QueryItemKey(TeamItemKind.Folder, folder.Id.ToString())] = folder.Name;
                }

                foreach (var query in mine.Queries)
                {
                    names[new QueryItemKey(TeamItemKind.Query, query.Id.ToString())] = query.Name;
                }
            }
            catch (TableProException)
            {
                // The refusal still says how many stayed.
            }
        }

        foreach (var item in request.Items)
        {
            names[item.Key] = item.Name;
        }

        return names;
    }

    private bool ShowsElsewhere(QueryMoveRequest request) => request.Items
        .SelectMany(item => item.ConnectionIds)
        .Any(id => !QueryMoveRequest.IsOf(id, _connectionId));

    // The copies say where they show: the core drops a link to a connection that isn't in this person's list.
    private async Task<bool> AnyElsewhereAsync(IReadOnlyList<TeamItemRef> copies)
    {
        try
        {
            var ids = copies.Select(copy => Guid.TryParse(copy.Id, out var id) ? id : Guid.Empty).ToHashSet();
            var mine = await _mine().ConfigureAwait(true);
            return mine.Queries.Any(query => ids.Contains(query.Id)
                && query.ConnectionId is { } connection && connection != _connectionId);
        }
        catch (TableProException)
        {
            // The copy is made. Only the notice needs this read.
            return false;
        }
    }

    private async Task<QueryMoveRequest> CountedAsync(QueryMoveRequest request)
    {
        if (!request.Items.Any(item => item.IsFolder))
        {
            return request;
        }

        if (request.From.TeamId is { } id)
        {
            return _library.Team(id) is { } team
                ? request.Counting(
                    [.. team.Folders.Select(folder => new QueryPlaceFolder(folder.Id, folder.ParentId, null))],
                    [.. team.Queries.Select(query => new QueryPlaceQuery(query.FolderId, query.ConnectionId))],
                    _connectionId)
                : request;
        }

        var mine = await _mine().ConfigureAwait(true);
        return request.Counting(
            [.. mine.Folders.Select(folder =>
                new QueryPlaceFolder(folder.Id.ToString(), folder.ParentId?.ToString(), folder.ConnectionId?.ToString()))],
            [.. mine.Queries.Select(query => new QueryPlaceQuery(query.FolderId?.ToString(), query.ConnectionId?.ToString()))],
            _connectionId);
    }

    // A move made under a sign-in that ended has nothing to go back to.
    private QueryPlace? Top(Stack<(QueryMoveRequest Request, TeamDestination Destination)> steps)
    {
        while (steps.TryPeek(out var step))
        {
            if (step.Destination == _library.Destination(step.Destination.TeamId))
            {
                return step.Request.To;
            }

            steps.Pop();
        }

        return null;
    }

    private TeamDestination? Destination(QueryMoveStatus move) =>
        Destination([.. new[] { move.From.TeamId, move.To.TeamId }.OfType<string>()]);

    private TeamDestination? Destination(IReadOnlyList<string> teams) =>
        teams.Count == 0 ? null : _library.Destination(teams[0]);

    private Task FailAsync(QueryMoveStatus? move, CoreError error) => error.Code == KeyErrors.Cancelled.Code
        ? Task.CompletedTask
        : _view.ShowFailedAsync(move, error.Code);
}
