using TablePro.App.Services;

namespace TablePro.App.Views;

// The query history and the saved queries beside the tabs.
public sealed partial class WorkspaceView
{
    public bool HistoryVisible => _layout.Side.IsOpen && SidePane.HoldsHistory;

    public bool SavedQueriesVisible => _layout.Side.IsOpen && SidePane.HoldsSavedQueries;

    public async Task ToggleHistoryAsync()
    {
        if (HistoryVisible)
        {
            HideSidePane();
            return;
        }

        await SidePane.ShowHistoryAsync(focus: true).ConfigureAwait(true);
    }

    public async Task ToggleSavedQueriesAsync()
    {
        if (SavedQueriesVisible)
        {
            HideSidePane();
            return;
        }

        await SidePane.ShowSavedQueriesAsync(focus: true).ConfigureAwait(true);
    }

    private async void OnHistoryRecorded(object? sender, EventArgs e)
    {
        if (HistoryVisible)
        {
            await SidePane.RefreshHistoryAsync().ConfigureAwait(true);
        }
    }

    private async void OnHistoryPulled(object? sender, EventArgs e)
    {
        if (HistoryVisible)
        {
            await SidePane.FollowHistoryAsync().ConfigureAwait(true);
        }
    }

    private async void OnScopeChanged(object? sender, EventArgs e) =>
        await SidePane.FollowScopeAsync().ConfigureAwait(true);

    private async void OnSavedQueriesChanged(object? sender, EventArgs e)
    {
        if (SavedQueriesVisible)
        {
            await SidePane.RefreshSavedQueriesAsync().ConfigureAwait(true);
        }
    }

    private void AttachSidePane()
    {
        SidePane.Attach(_workbench, _connection);
        SidePane.ShowRequested += OnSidePaneShown;
        SidePane.CloseRequested += (_, _) =>
        {
            HideSidePane();
            ActiveTab?.FocusContent();
        };
        SidePane.OpenRequested += (_, sql) =>
        {
            UncoverTabs();
            NewQueryTab(sql);
        };
        SidePane.InsertRequested += (_, sql) =>
        {
            UncoverTabs();
            InsertQuery(sql);
        };
        SidePane.TeamQueryRequested += (_, query) =>
        {
            UncoverTabs();
            OpenTeamQuery(query);
        };
        SidePane.SaveRequested += async (_, sql) => await SaveQueryAsync(sql).ConfigureAwait(true);
    }
}
