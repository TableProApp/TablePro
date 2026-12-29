using TablePro.Interop;

namespace TablePro.App.Model;

// Which string says what about a move; a Plural names one with a form per count.
public static class QueryMoveWords
{
    // Null for a code whose general wording fits a move too.
    public static string? CodeKey(string code) => code switch
    {
        TeamProblems.SeatRequired => "QueryMoveCode_seat_required",
        TeamLibraryModel.NotWritable or "role" or "library_write_forbidden" => "QueryMoveCode_not_writable",
        "sync.team_library.id_case_collision" => "QueryMoveCode_id_case_collision",
        "too_large" => "QueryMoveCode_too_large",
        "quota_exceeded" => "QueryMoveCode_quota_exceeded",
        _ => null,
    };

    // Null for a code that reads the same beside a move.
    public static string? SaveKey(string code) => code switch
    {
        TeamLibraryModel.NotWritable => "TeamSaveReadOnly",
        TeamProblems.SeatRequired or TeamLibraryModel.UnknownTeam => "TeamSaveNeedsSeat",
        "sync.signed_out" => "TeamSaveSignIn",
        _ => null,
    };

    // "Can see it" for one item, "can see them" for more.
    public static string ConsequenceKey(QueryMoveRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        return (request.From.IsMyQueries, request.To.IsMyQueries) switch
        {
            (true, _) => "QueryMoveIntoTeam",
            (_, true) => "QueryMoveOutOfTeam",
            _ => "QueryMoveBetweenTeams",
        };
    }

    public const string HiddenAlone = "QueryMoveHiddenAlone";

    // What a move takes that the pane doesn't show, null when it shows everything. Alone is the folders' only query.
    public static string? HiddenKey(QueryMoveRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);
        return (request.Items.Sum(item => item.QueryCount), request.Items.Sum(item => item.HiddenCount)) switch
        {
            (_, 0) => null,
            (1, _) => HiddenAlone,
            _ => "QueryMoveHidden",
        };
    }

    public static string NoticeKey(QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return move.State switch
        {
            QueryMoveState.Differs => "QueryMoveNotice_TwoVersions",
            QueryMoveState.Refused => "QueryMoveNotice_NotMoved",
            QueryMoveState.CameBack => "QueryMoveNotice_PutBack",
            _ => "QueryMoveNotice_NotFinished",
        };
    }

    // The code whose words say why a move stands where it does, null while it finishes by itself.
    public static string? ReasonCode(QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(move);
        return move.State switch
        {
            QueryMoveState.Blocked blocked => blocked.Code,
            QueryMoveState.Refused refused => refused.Code,
            QueryMoveState.CameBack => "sync.team_library.came_back",
            _ => move.HasSource ? null : TeamLibraryModel.ItemGone,
        };
    }
}
