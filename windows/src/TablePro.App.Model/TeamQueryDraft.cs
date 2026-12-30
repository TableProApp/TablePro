using TablePro.Interop;

namespace TablePro.App.Model;

// A team's query in the dialog that edits its name, folder, keyword and SQL, saved as often as it takes.
public sealed class TeamQueryDraft
{
    private readonly TeamLibraryModel _library;
    private readonly string _team;
    private TeamQueryEdit? _typed;
    private TeamQueryEdit? _sent;

    public TeamQueryDraft(TeamLibraryModel library, TeamQuery query)
    {
        ArgumentNullException.ThrowIfNull(library);
        ArgumentNullException.ThrowIfNull(query);
        _library = library;
        _team = query.Team;
        Opened = TeamQueryOrigin.Of(query).Edit();
    }

    public TeamQueryEdit Opened { get; }

    public Task<TeamSaveOutcome> SaveAsync(Func<TeamQueryEdit> typed)
    {
        ArgumentNullException.ThrowIfNull(typed);
        return _library.SaveQueryAsync(_team, () =>
        {
            var now = typed();
            var before = Opened;
            var over = _library.Opened(_team, Opened);
            // A save whose end couldn't be read may have landed. The library then shows it, and it is no one else's change.
            if (_sent is { } sent && _typed is { } last && _library.Query(_team, Opened.Id) is { } shown
                && TeamQueryOrigin.Of(shown).Edit() is var landed && IsSame(landed, sent))
            {
                before = last;
                over = landed;
            }

            _typed = now;
            _sent = Over(over, before, now);
            return (over, _sent);
        });
    }

    // A field the person left alone takes what the copy it is saved over has.
    private static TeamQueryEdit Over(TeamQueryEdit over, TeamQueryEdit before, TeamQueryEdit now) => over with
    {
        Name = now.Name == before.Name ? over.Name : now.Name,
        Query = now.Query == before.Query ? over.Query : now.Query,
        Keyword = now.Keyword == before.Keyword ? over.Keyword : now.Keyword,
        FolderId = now.FolderId == before.FolderId ? over.FolderId : now.FolderId,
    };

    private static bool IsSame(TeamQueryEdit one, TeamQueryEdit other) => one.Name == other.Name
        && TeamQueryOrigin.SameText(one.Query, other.Query)
        && (one.Keyword ?? string.Empty) == (other.Keyword ?? string.Empty)
        && string.Equals(one.FolderId, other.FolderId, StringComparison.OrdinalIgnoreCase);
}
