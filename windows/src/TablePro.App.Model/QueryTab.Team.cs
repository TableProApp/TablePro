namespace TablePro.App.Model;

// What a tab on a team's query shows and asks, which its view words.
public interface ITeamQueryView
{
    // The conflicts the library has, for the person to choose in.
    Task ResolveTeamConflictsAsync();

    // Offers to keep the text in My Queries.
    Task ShowTeamSaveFailedAsync(string name, string code, string text);

    // Saved on this computer, and sent once the code no longer holds.
    void ShowTeamSaveWaits(string? code);
}

// A tab that edits a team's query where it is.
public sealed partial class QueryTab
{
    private readonly ITeamQueryView? _teamView;
    private readonly TeamLibraryModel? _teams;

    public TeamQueryOrigin? TeamQuery { get; private set; }

    private bool TeamUnsaved => TeamQuery?.IsUnsaved(_view.WholeText) == true;

    private bool DocumentUnsaved => FileUnsaved || TeamUnsaved;

    // The team library was read again, or the tab came back. A save under way follows by itself once it ended.
    public void FollowTeamQuery()
    {
        if (_saving is not { IsCompleted: false })
        {
            FollowTeamQueryNow();
        }
    }

    private void FollowTeamQueryNow()
    {
        // After a failed read the library still shows what it had before, which could be older than this tab's own save.
        if (TeamQuery is not { } origin || _files is null || _work.IsClosed || _teams is not { LoadFailure: null } teams
            || teams.Query(origin.TeamId, origin.Id) is not { } current)
        {
            return;
        }

        var (next, text) = origin.Following(current, _view.WholeText, teams.Held(origin.TeamId, origin.Id) is not null);
        TeamQuery = next;
        AutomaticTitle = next.Name;
        if (text is not null)
        {
            _files.ReplaceText(text);
        }

        var dirty = TeamUnsaved;
        if (next != origin || dirty != IsDirty)
        {
            IsDirty = dirty;
            StateChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    // False keeps the tab with its text: the team didn't take it, and nothing else holds it.
    private async Task<bool> SaveTeamQueryAsync(TeamQueryOrigin origin, TeamLibraryModel teams, ITeamQueryView view)
    {
        if (!TeamUnsaved)
        {
            return true;
        }

        var text = _view.WholeText;
        var opened = origin.Edit();
        switch (await teams.SaveQueryAsync(origin.TeamId, opened, opened with { Query = text }).ConfigureAwait(true))
        {
            case TeamSaveOutcome.Saved saved:
                TeamQuery = origin with { Query = text, Unsettled = false };
                if (saved.Waits)
                {
                    view.ShowTeamSaveWaits(saved.Code);
                }

                break;
            case TeamSaveOutcome.Conflict:
                TeamQuery = origin with { Unsettled = true };
                await view.ResolveTeamConflictsAsync().ConfigureAwait(true);
                break;
            case TeamSaveOutcome.Failed failed:
                await view.ShowTeamSaveFailedAsync(origin.Name, failed.Code, text).ConfigureAwait(true);
                break;
        }

        FollowTeamQueryNow();
        UpdateDirty();
        return !TeamUnsaved;
    }
}
