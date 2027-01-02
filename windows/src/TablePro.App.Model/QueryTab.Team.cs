namespace TablePro.App.Model;

// What a tab on a team's query shows and asks, which its view words.
public interface ITeamQueryView
{
    // The conflicts the library has, for the person to choose in.
    Task ResolveTeamConflictsAsync();

    // Offers to keep the text in My Queries, as a new query when the team no longer has this one. True once it is there.
    // Text is what the tab has when the person takes the offer.
    Task<bool> ShowTeamSaveFailedAsync(string name, string code, Func<string> text);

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
        FollowLiveVault();
        if (_saving is not { IsCompleted: false })
        {
            FollowTeamQueryNow();
        }
    }

    // Seen: the person just answered in the conflict dialog.
    private void FollowTeamQueryNow(bool seen = false)
    {
        // After a failed read the library still shows what it had before, which could be older than this tab's own save.
        if (TeamQuery is not { } origin || _files is null || _work.IsClosed || _teams is not { LoadFailure: null } teams
            || teams.Query(origin.TeamId, origin.Id) is not { } current)
        {
            return;
        }

        var held = teams.Held(origin.TeamId, origin.Id) is not null;
        // A text edited together follows the others in it, and the core looks at what was saved.
        var (next, text) = Live?.Session is null
            ? origin.Following(current, _view.WholeText, held, seen)
            : (held ? origin with { Unsettled = true } : TeamQueryOrigin.Of(current), null);
        TeamQuery = next;
        AutomaticTitle = next.Name;
        if (text is not null)
        {
            _files.ReplaceText(text);
        }

        Live?.Session?.SavedQueryChanged();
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

        var text = string.Empty;
        var asked = false;
        var seen = false;
        var saving = teams.SaveQueryAsync(origin.TeamId, () =>
        {
            FollowTeamQueryNow();
            if (!TeamUnsaved || TeamQuery is not { } now)
            {
                return null;
            }

            asked = true;
            text = _view.WholeText;
            Live?.Session?.Saves(text);
            TeamQuery = origin = now with { Sent = text };
            var opened = teams.Opened(now.TeamId, now.Edit());
            return (opened, opened with { Query = text });
        });
        switch (await saving.ConfigureAwait(true))
        {
            case TeamSaveOutcome.Saved saved when asked:
                TeamQuery = origin with { Query = text, Unsettled = false, Sent = null };
                if (saved.Waits)
                {
                    view.ShowTeamSaveWaits(saved.Code);
                }

                break;
            case TeamSaveOutcome.Conflict:
                TeamQuery = origin with { Unsettled = true };
                await view.ResolveTeamConflictsAsync().ConfigureAwait(true);
                seen = true;
                break;
            case TeamSaveOutcome.Failed failed:
                if (await view.ShowTeamSaveFailedAsync(origin.Name, failed.Code, () => _view.WholeText).ConfigureAwait(true)
                    && failed.Code == TeamLibraryModel.ItemGone)
                {
                    TeamQuery = null;
                    Live?.Leave();
                }

                break;
        }

        FollowTeamQueryNow(seen);
        UpdateDirty();
        return !TeamUnsaved;
    }
}
