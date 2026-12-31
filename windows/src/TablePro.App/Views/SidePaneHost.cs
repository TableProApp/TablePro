using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The query history, the saved queries or the assistant beside the tabs, one at a time. The workspace says where the
// pane goes and whether it shows; this keeps what each one held while another is up.
internal sealed partial class SidePaneHost : UserControl
{
    private Workbench _workbench = null!;
    private OpenConnection _connection = null!;
    private DatabaseSession? _session;

    // The pane reads one connection's runs, so a session of another id builds a new one.
    private HistoryPane? _historyPane;
    private Guid _historyConnection;
    private bool _openingHistory;
    private SavedQueriesPane? _savedPane;
    private bool _openingSaved;
    private bool _held;

    public SidePaneHost()
    {
        IsTabStop = false;
        HorizontalContentAlignment = HorizontalAlignment.Stretch;
        VerticalContentAlignment = VerticalAlignment.Stretch;
    }

    // A pane took the host, which the workspace brings into view.
    internal event EventHandler? ShowRequested;

    internal event EventHandler? CloseRequested;

    internal event EventHandler<string>? OpenRequested;

    internal event EventHandler<string>? InsertRequested;

    internal event EventHandler<string>? SaveRequested;

    internal event EventHandler<TeamQuery>? TeamQueryRequested;

    internal bool HoldsHistory => Content is HistoryPane;

    internal bool HoldsSavedQueries => Content is SavedQueriesPane;

    internal bool HoldsAssistant => Content is AssistantPane;

    internal void Attach(Workbench workbench, OpenConnection connection)
    {
        _workbench = workbench;
        _connection = connection;
    }

    internal void SetSession(DatabaseSession? session) => _session = session;

    internal void Show(UserControl pane)
    {
        Content = pane;
        pane.IsEnabled = !_held;
        AutomationProperties.SetName(this, AutomationProperties.GetName(pane));
        ShowRequested?.Invoke(this, EventArgs.Empty);
    }

    internal void FocusContent()
    {
        switch (Content)
        {
            case HistoryPane history:
                history.FocusSearch();
                break;
            case SavedQueriesPane saved:
                saved.FocusTree();
                break;
            case AssistantPane assistant:
                assistant.FocusComposer();
                break;
        }
    }

    internal void SetHeld(bool held)
    {
        _held = held;
        if (Content is Control pane)
        {
            pane.IsEnabled = !held;
        }
    }

    internal Task RefreshHistoryAsync() => _historyPane?.RefreshAsync() ?? Task.CompletedTask;

    internal Task FollowHistoryAsync() => _historyPane?.FollowAsync() ?? Task.CompletedTask;

    internal Task RefreshSavedQueriesAsync() => _savedPane?.RefreshAsync() ?? Task.CompletedTask;

    // The pane shows again after a time out of sight.
    internal Task CatchUpAsync() => Content switch
    {
        HistoryPane => ShowHistoryAsync(focus: false),
        SavedQueriesPane => ShowSavedQueriesAsync(focus: false),
        _ => Task.CompletedTask,
    };

    internal bool ListsEveryConnection => _historyPane is { ListsEveryConnection: true };

    // One connection's pane is its own whatever the project; only the every-connection list follows the scope,
    // which a move or a delete changes as a switch does.
    internal Task FollowScopeAsync() => _historyPane?.ShowProjectAsync(_workbench.ActiveProject) ?? Task.CompletedTask;

    internal async Task RevealAsync(SavedQueryPlace place)
    {
        if (_savedPane is { } pane)
        {
            await pane.RevealAsync(place).ConfigureAwait(true);
        }
    }

    // The store opens once for the app; a pane without one says the history is unavailable.
    internal async Task ShowHistoryAsync(bool focus)
    {
        if (_session is not { } session || _openingHistory)
        {
            return;
        }

        var pane = _historyPane;
        if (pane is null || _historyConnection != session.Id)
        {
            _openingHistory = true;
            QueryHistory? history;
            try
            {
                history = await _workbench.GetHistoryAsync().ConfigureAwait(true);
            }
            finally
            {
                _openingHistory = false;
            }

            if (!ReferenceEquals(_session, session))
            {
                return;
            }

            // A file opened without saving gets a new id each time it opens, so its pane lists the runs of every
            // connection the active project holds.
            var connection = _connection.ConnectionId is null ? (Guid?)null : session.Id;
            var project = connection is null ? _workbench.ActiveProject : null;
            var list = history is null
                ? null
                : new HistoryList(new CoreHistoryStore(history), connection, projectId: project);
            pane = new HistoryPane(list)
            {
                CanSaveQuery = _connection.ConnectionId is not null,
            };
            pane.OpenRequested += (_, sql) => OpenRequested?.Invoke(this, sql);
            pane.SaveRequested += (_, sql) => SaveRequested?.Invoke(this, sql);
            pane.CloseRequested += (_, _) => CloseRequested?.Invoke(this, EventArgs.Empty);
            _historyPane = pane;
            _historyConnection = session.Id;
        }

        Show(pane);
        if (focus)
        {
            pane.FocusSearch();
        }

        await pane.RefreshAsync().ConfigureAwait(true);
    }

    // The store opens once for the app, in the saved queries' database; a pane without one says they are unavailable.
    internal async Task ShowSavedQueriesAsync(bool focus)
    {
        if (_session is not { } session || _connection.ConnectionId is not { } connectionId || _openingSaved)
        {
            return;
        }

        var pane = _savedPane;
        if (pane is null)
        {
            _openingSaved = true;
            SavedQueries? store;
            try
            {
                store = await _workbench.GetSavedQueriesAsync().ConfigureAwait(true);
            }
            finally
            {
                _openingSaved = false;
            }

            if (!ReferenceEquals(_session, session))
            {
                return;
            }

            pane = new SavedQueriesPane(store, connectionId, () => _connection.Name, _workbench);
            pane.InsertRequested += (_, sql) => InsertRequested?.Invoke(this, sql);
            pane.OpenRequested += (_, sql) => OpenRequested?.Invoke(this, sql);
            pane.TeamQueryRequested += (_, query) => TeamQueryRequested?.Invoke(this, query);
            pane.CloseRequested += (_, _) => CloseRequested?.Invoke(this, EventArgs.Empty);
            _savedPane = pane;
        }

        Show(pane);
        await pane.RefreshAsync().ConfigureAwait(true);
        if (focus)
        {
            pane.FocusTree();
        }
    }
}
