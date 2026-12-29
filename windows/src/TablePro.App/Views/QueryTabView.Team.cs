using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// A tab on a team's query (docs/decisions/0064-moving-saved-queries.md): what QueryTab asks and says about it, and the
// library it follows.
public sealed partial class QueryTabView
{
    // Set by the workspace: keeps a text in My Queries under a name asked for, false when nothing was kept.
    internal Func<string, string, Task<bool>>? KeepsQuery { get; set; }

    internal bool Edits(TeamQuery query) => _model.TeamQuery?.Is(query) == true;

    // The tab shows again, and the library can have changed meanwhile.
    internal void FollowTeamQuery() => _model.FollowTeamQuery();

    private void FollowTeamLibrary()
    {
        _workbench.TeamLibraryChanged += OnTeamLibraryChanged;
        _model.FollowTeamQuery();
        // A restored tab can be the first to need the library.
        _workbench.RefreshTeamLibrary();
    }

    private void OnTeamLibraryChanged(object? sender, EventArgs e)
    {
        _model.FollowTeamQuery();
        if (TeamSaveBar.IsOpen && (_model.TeamQuery is not { } query
            || (_workbench.TeamLibrary is { LoadFailure: null } library && !library.IsUnsent(query.TeamId, query.Id))))
        {
            TeamSaveBar.IsOpen = false;
        }
    }

    Task ITeamQueryView.ResolveTeamConflictsAsync() => TeamDialogs.ResolveConflictsAsync(Owner, _workbench);

    async Task<bool> ITeamQueryView.ShowTeamSaveFailedAsync(string name, string code, Func<string> text)
    {
        var keeps = CanSaveQuery ? KeepsQuery : null;
        return await QueryMoveDialogs.SaveFailedAsync(Owner, name, code, keeps is not null).ConfigureAwait(true)
            && keeps is not null
            && await keeps(text(), name).ConfigureAwait(true);
    }

    void ITeamQueryView.ShowTeamSaveWaits(string? code)
    {
        TeamSaveBar.Title = Strings.Get("TeamSaveWaitsTitle");
        TeamSaveBar.Message = QueryMoveText.SaveWaits(code);
        // Narrator reads an InfoBar when it opens, not when its text changes.
        TeamSaveBar.IsOpen = false;
        TeamSaveBar.IsOpen = true;
    }
}
