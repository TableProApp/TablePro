using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// A run that ended out of sight notifies, worded as macOS words it: the connection, its database, the outcome.
public sealed partial class WorkspaceView
{
    private async void OnRunEnded(object? sender, RunEnd end)
    {
        NotifyRunEnded(sender, end);
        if (end.ChangesTables)
        {
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    private void NotifyRunEnded(object? sender, RunEnd end)
    {
        // The license ask's one moment, whether or not the run was in sight.
        if (end is { Cancelled: false, Failure: null })
        {
            Host?.NoteQueryFinished();
            if (_connection.Session is { } session)
            {
                _workbench.UsageData?.QueryExecuted(session.EngineId);
            }
        }

        if (sender is not QueryTabView query
            || !FinishNotice.Tells(_workbench.Settings, end, FinishNotifications.IsInView(query)))
        {
            return;
        }

        var duration = FinishNotice.Duration(
            end.Elapsed,
            Strings.Get("DurationHoursMinutes"),
            Strings.Get("DurationMinutesSeconds"),
            Strings.Get("DurationSeconds"));
        var body = end switch
        {
            // The server's message stays in the app: it can quote the values it refused, and a notification shows anywhere.
            { Failure: not null } => Strings.Format("NotifyFailed", duration),
            { Rows: { } rows } => Strings.Plural("NotifyRows", rows, rows, duration),
            { RowsAffected: { } affected } => Strings.Plural("NotifyAffected", affected, affected, duration),
            _ => Strings.Format("NotifyDone", duration),
        };
        var group = _connection.ConnectionId?.ToString("N") ?? _connection.Title;
        FinishNotifications.Post(query, query.NoticeKey, group, _connection.Title, query.ShownDatabase, body);
    }

    // The tab a clicked notification came from comes forward; false when this workspace does not hold it.
    internal bool SelectTab(object content)
    {
        foreach (var item in _tabManager.TabItems)
        {
            if (ReferenceEquals(_tabManager.ContentOf(item), content))
            {
                _tabManager.SelectedItem = item;
                return true;
            }
        }

        return false;
    }
}
