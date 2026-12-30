using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// Two teams this account edits and what a move of their queries needs, over the scripted calls.
internal sealed class QueryMoveFixture
{
    public const string Acme = "team_acme";
    public const string Beta = "team_beta";

    public static readonly Guid Connection = Guid.Parse("11111111-1111-1111-1111-111111111111");

    public QueryMoveFixture()
    {
        Calls.Teams = [Team(Acme), Team(Beta, [])];
        Library = new TeamLibraryModel(() => Task.FromResult<ITeamCalls>(Calls), () => Session);
    }

    public FakeTeamCalls Calls { get; } = new();

    public string? Session { get; set; } = "session-1";

    public TeamLibraryModel Library { get; }

    public static QueryPlace AcmePlace { get; } = new(Acme);

    public static TeamItem Query(string id, string name, string sql, string? folder = null, string? connection = null) => new(
        TeamItemKind.Query,
        id,
        System.Text.Json.JsonSerializer.Serialize(new Dictionary<string, object?>
        {
            ["name"] = name,
            ["query"] = sql,
            ["folder_client_id"] = folder,
            ["connection_client_id"] = connection,
        }),
        null,
        null);

    public static TeamItem Folder(string id, string name, string? parent = null) => new(
        TeamItemKind.Folder,
        id,
        System.Text.Json.JsonSerializer.Serialize(new Dictionary<string, object?>
        {
            ["name"] = name,
            ["parent_client_id"] = parent,
        }),
        null,
        null);

    public static TeamLibraryTeam Team(
        string id,
        IReadOnlyList<TeamItem>? items = null,
        TeamRole? role = TeamRole.Editor,
        TeamAccess? access = null) => new(
        id,
        id == Acme ? "Acme" : "Beta",
        role,
        role is TeamRole.Owner or TeamRole.Admin or TeamRole.Editor,
        items ??
        [
            Folder("F-1", "Reports"),
            Folder("F-2", "Old", "f-1"),
            Query("Q-1", "Revenue", "SELECT 1", "F-1", Connection.ToString()),
            Query("Q-2", "Churn", "SELECT 2", "F-2"),
            Query("Q-3", "Loose", "SELECT 3"),
        ],
        Access: access);

    public static QueryMoveStatus Move(
        QueryMoveState state,
        string id = "Q-3",
        QueryPlace? from = null,
        QueryPlace? to = null,
        bool hasSource = true) => new(
        new TeamItemRef(TeamItemKind.Query, id),
        "Loose",
        from ?? AcmePlace,
        to ?? QueryPlace.MyQueries,
        hasSource,
        state);

    public static QueryMoveState.Differs TwoVersions { get; } = new(
        new QueryCopy("s", "Loose", "SELECT 3", null, null),
        new QueryCopy("t", "Loose", "SELECT 4", null, null),
        ["query"],
        false,
        true,
        false,
        false);

    public IReadOnlyList<QueryRow> Rows(SavedQueryList? mine = null) =>
        QueryLibraryTree.Build(mine ?? new SavedQueryList([], []), Library.Teams, Library.Moves);

    public QueryRow Row(string id, SavedQueryList? mine = null) => Rows(mine)
        .SelectMany(row => row.Flat)
        .First(row => string.Equals(row.Id, id, StringComparison.OrdinalIgnoreCase));

    public QueryMoveSelection Selection(params string[] ids) => QueryMoveSelection.Of(ids.Select(id => Row(id)))!;
}
