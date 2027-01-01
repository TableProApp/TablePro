using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// Moving saved queries in words, worded as the macOS app words it.
internal static class QueryMoveText
{
    public static string Place(TeamLibraryModel library, QueryPlace place)
    {
        ArgumentNullException.ThrowIfNull(library);
        ArgumentNullException.ThrowIfNull(place);
        return place.TeamId is { } team ? TeamText.Team(library.TeamName(team)) : Strings.Get("MyQueries");
    }

    public static string Code(string code) =>
        QueryMoveWords.CodeKey(code) is { } key ? Strings.Get(key) : TeamText.Problem(code);

    private static string Waiting(string? code) => code switch
    {
        null => Strings.Get("QueryMoveWaitingMessage"),
        "sync.network" => Strings.Get("QueryMoveWaitingOffline"),
        _ => Strings.Sentences(Waits(code), Strings.Get("QueryMoveWaitingAfter")),
    };

    private static string Waits(string code) =>
        QueryMoveWords.CodeKey(code) is { } key ? Strings.Get(key) : TeamText.Waits(code);

    public static string Title(TeamLibraryModel library, QueryMoveRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        var to = Place(library, request.To);
        return request.Items is [var only]
            ? Strings.Format("QueryMoveTitle", only.Name, to)
            : Strings.Plural("QueryMoveItemsTitle", request.Items.Count, request.Items.Count, to);
    }

    public static string Message(TeamLibraryModel library, QueryMoveRequest request, bool createsKeys)
    {
        ArgumentNullException.ThrowIfNull(request);
        var queries = request.Items.Sum(item => item.QueryCount);
        var hidden = request.Items.Sum(item => item.HiddenCount);
        var inside = request.Items is [{ IsFolder: true }] ? "QueryMoveFolderQueries" : "QueryMoveFoldersQueries";
        return Strings.Sentences(
            Strings.Plural(
                QueryMoveWords.ConsequenceKey(request),
                request.Items.Count,
                Place(library, request.To),
                Place(library, request.From)),
            queries == 0 ? null : Strings.Plural(inside, queries, queries),
            QueryMoveWords.HiddenKey(request) switch
            {
                null => null,
                QueryMoveWords.HiddenAlone => Strings.Get(QueryMoveWords.HiddenAlone),
                var key => Strings.Plural(key, hidden, hidden),
            },
            request.From.TeamId is { } from && library.HistoryOf(from) is not null
                ? Strings.Format("QueryMoveLeavesVersions", Place(library, request.From))
                : null,
            createsKeys ? Strings.Get("QueryMoveCreatesKeys") : null);
    }

    public static string Notice(QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return Strings.Format(QueryMoveWords.NoticeKey(move), move.Name);
    }

    public static string Reason(QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return Strings.Sentences(
            QueryMoveWords.ReasonCode(move) is { } code ? Code(code) : Strings.Get("QueryMoveWaitingMessage"),
            move.State is QueryMoveState.Refused { KeptBoth: true } ? Strings.Get("QueryMoveBothStay") : null);
    }

    public static string Mark(QueryMoveMark? mark) => mark is { } shown ? Strings.Get("QueryMoveMark_" + shown) : string.Empty;

    public static (string Title, string Message) Notice(QueryMoveNotice notice)
    {
        ArgumentNullException.ThrowIfNull(notice);
        return notice.Kind switch
        {
            QueryMoveNoticeKind.KeptBoth => (Strings.Get("QueryMoveKeptBothTitle"), Strings.Get("QueryMoveKeptBothMessage")),
            QueryMoveNoticeKind.Waits => (Strings.Get("QueryMoveWaitsTitle"), Waiting(notice.Code)),
            QueryMoveNoticeKind.MovedElsewhere =>
                (Strings.Get("QueryMoveElsewhereTitle"), Strings.Get("QueryMoveElsewhereMessage")),
            _ => (Strings.Get("QueryCopyElsewhereTitle"), Strings.Get("QueryMoveElsewhereMessage")),
        };
    }

    // Why a save of a team's query left the change in its tab.
    public static string SaveFailure(string code) =>
        QueryMoveWords.SaveKey(code) is { } key ? Strings.Get(key) : Code(code);

    public static string SaveWaits(string? code) => code is null
        ? Strings.Get("TeamSaveQueued")
        : Strings.Sentences(Waits(code), TeamProblems.SaysWhereEditsStay(code) ? null : Strings.Get("TeamPublishKept"));
}
