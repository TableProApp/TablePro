namespace TablePro.App.Model;

// A vault's query edited together with others (core ADR 0164).
public sealed partial class QueryTab
{
    // Null for a tab that has no team query.
    public LiveQueryEditing? Live { get; }

    public bool CanEditTogether => LiveOrigin is not null;

    public bool IsEditingTogether => Live is { Session: not null } or { IsJoining: true };

    // Whether the notice of an end has a button. That can change while the notice stays the same.
    public bool OffersLiveAgain => Live?.Notice is LiveNotice.Ended && CanEditTogether;

    public bool ShowsLiveBar => CanEditTogether || IsEditingTogether;

    // For F6, as they show from the top.
    public IReadOnlyList<QueryTabPart> PartsAfterTheEditor =>
        ShowsLiveBar ? [QueryTabPart.LiveBar, QueryTabPart.Results] : [QueryTabPart.Results];

    private LiveOrigin? LiveOrigin => Live is not null && TeamQuery is { } origin && !_work.IsClosed
        && _teams?.CanEditTogether(origin.TeamId) == true
            ? new LiveOrigin(origin.TeamId, origin.Id, _teams.Query(origin.TeamId, origin.Id)?.Sql ?? origin.Query)
            : null;

    public Task EditTogetherAsync() => LiveOrigin is { } origin ? Live!.JoinAsync(origin) : Task.CompletedTask;

    public Task StartOverTogetherAsync() => LiveOrigin is { } origin ? Live!.StartOverAsync(origin) : Task.CompletedTask;

    private void FollowLiveVault()
    {
        if (Live is not { } live || TeamQuery is not { } origin || _work.IsClosed)
        {
            return;
        }

        if (_teams?.Team(origin.TeamId) is not null)
        {
            live.VaultIsBack();
        }

        if (!CanEditTogether)
        {
            live.EndStopped(_teams?.HasLost(origin.TeamId) == true);
        }
    }

    // Somebody else can have changed the statement after the person read it. Start is null for the whole text.
    private async Task<bool> LiveAllowsAsync(int? start, int length)
    {
        if (Live is not { Session: { } session } live
            || session.RunWarning(start ?? 0, start is null ? int.MaxValue : length) is not { } warning)
        {
            return true;
        }

        _confirming = true;
        try
        {
            return await live.ConfirmRunAsync(warning).ConfigureAwait(true);
        }
        finally
        {
            _confirming = false;
        }
    }
}

public enum QueryTabPart
{
    LiveBar,
    Results,
}
