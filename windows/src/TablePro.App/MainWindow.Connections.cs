using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Opening, showing and closing the connections a window holds.
public sealed partial class MainWindow
{
    public void NewConnection()
    {
        if (!IsPrimary)
        {
            _primary.NewConnection();
            return;
        }

        ShowForm(null);
    }

    public void NewConnection(ConnectionDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        if (!IsPrimary)
        {
            _primary.NewConnection(draft);
            return;
        }

        ShowForm(null, draft);
    }

    public void EditConnection(SavedConnection connection)
    {
        ArgumentNullException.ThrowIfNull(connection);
        ShowForm(connection);
    }

    public void Connect(SavedConnection connection) => Connect(connection, typed: null);

    // Typed: what the form that saved the connection held.
    private void Connect(SavedConnection connection, ConnectionSecrets? typed)
    {
        ArgumentNullException.ThrowIfNull(connection);
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.Connect(connection, typed);
            return;
        }

        ConnectSaved(connection, typed);
    }

    private OpenConnection ConnectSaved(SavedConnection connection, ConnectionSecrets? typed = null)
    {
        var open = Open(new SessionConnection
        {
            ConnectionId = connection.Id,
            Name = connection.Name,
            EngineId = connection.EngineId,
            RecordedType = connection.RecordedType,
        }, typed);
        open.Mark(connection.EngineId, connection.Color, connection.RecordedType);
        open.SetAiPolicy(connection.AiPolicy ?? AiPolicy.Ask);
        // The tags come from the library's snapshot, which names each one.
        _ = RefreshMarksAsync();
        return open;
    }

    // A team's copy, which this computer never saves: it opens like a file, with no saved connection behind it.
    public void Connect(TeamConnectionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.Connect(row);
            return;
        }

        var open = Open(new SessionConnection
        {
            TeamRow = row.Origin,
            Name = row.Name,
            EngineId = row.Connection.EngineId,
            RecordedType = row.Connection.RecordedType,
        });
        Mark(open, row);
    }

    // A restored team row and one the team changed take the copy's colour and AI level as the team holds them now.
    private void MarkTeamRows()
    {
        foreach (var open in _open)
        {
            if (open.TeamRow is { } origin && _workbench.TeamLibrary.Connection(origin) is { } row)
            {
                Mark(open, row);
            }
        }
    }

    // A teammate's level never lets the assistant send more than Ask from this computer.
    private static void Mark(OpenConnection open, TeamConnectionRow row)
    {
        open.Mark(row.Connection.EngineId, row.Connection.Color, row.Connection.RecordedType);
        open.SetAiPolicy(row.Connection.AiPolicy == AiPolicy.Never ? AiPolicy.Never : AiPolicy.Ask);
    }

    public async Task OpenSampleAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.OpenSampleAsync();
            return;
        }

        try
        {
            Connect(await _workbench.InstallSampleAsync());
        }
        catch (Exception exception) when (exception is TableProException or IOException or UnauthorizedAccessException)
        {
            ShowHome();
            _home.ShowMessage(Strings.Error(exception), InfoBarSeverity.Error);
        }
    }

    // The person opened it, so its connect may ask before a team row uses this computer's credentials.
    private OpenConnection Open(SessionConnection origin, ConnectionSecrets? typed = null)
    {
        var open = _open.FirstOrDefault(item => item.IsSame(origin));
        if (open is null)
        {
            open = Add(origin);
            open.ConnectWhenShownByPerson();
        }

        if (typed is not null)
        {
            open.ConnectNextWith(typed);
        }

        Select(open);
        if (open.State == ConnectionState.Failed)
        {
            _ = open.ConnectAsync(byPerson: true);
        }

        return open;
    }

    // Another database of a server whose databases hold their own schemas opens as its own rail item, as Linux opens
    // it beside the connection; one already open, the connection's own included, is brought forward.
    private OpenConnection? OpenDatabase(OpenConnection from, string database)
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            return _primary.OpenDatabase(from, database);
        }

        if (from.TeamRow is { } row)
        {
            return OpenTeamDatabase(from, row, database);
        }

        if (from.ConnectionId is not { } id)
        {
            return null;
        }

        var own = _open.FirstOrDefault(item => item.Matches(id, null) && item.Database is null);
        if (own is not null && own.View.OwnDatabase == database)
        {
            Select(own);
            return own;
        }

        var open = Open(new SessionConnection
        {
            ConnectionId = id,
            Name = from.Name,
            EngineId = from.Origin.EngineId,
            RecordedType = from.RecordedType,
            Database = database,
        });
        open.Mark(from.Origin.EngineId, from.Color, from.RecordedType);
        open.SetAiPolicy(from.AiPolicy);
        open.SetTags(from.Tags);
        ShowCue(open);
        return open;
    }

    // A team's copy opens in another database as a saved connection does, read from the team at its connect.
    private OpenConnection OpenTeamDatabase(OpenConnection from, SessionTeamRow row, string database)
    {
        var own = _open.FirstOrDefault(item => item.Matches(row) && item.Database is null);
        if (own is not null && own.View.OwnDatabase == database)
        {
            Select(own);
            return own;
        }

        var open = Open(new SessionConnection
        {
            TeamRow = row,
            Name = from.Name,
            EngineId = from.Origin.EngineId,
            RecordedType = from.RecordedType,
            Database = database,
        });
        open.Mark(from.Origin.EngineId, from.Color, from.RecordedType);
        open.SetAiPolicy(from.AiPolicy);
        ShowCue(open);
        return open;
    }

    private async Task RefreshMarksAsync()
    {
        if (!_open.Any(open => open.ConnectionId is not null))
        {
            return;
        }

        try
        {
            var snapshot = await _workbench.Library.GetSnapshotAsync();
            foreach (var open in _open)
            {
                if (snapshot.Connections.FirstOrDefault(saved => saved.Id == open.ConnectionId) is { } saved)
                {
                    open.Mark(saved.EngineId, saved.Color, saved.RecordedType);
                    open.SetAiPolicy(saved.AiPolicy ?? AiPolicy.Ask);
                    open.SetTags([.. saved.Tags
                        .Select(id => snapshot.Tags.FirstOrDefault(tag => tag.Id == id))
                        .OfType<ConnectionTag>()]);
                    if (ReferenceEquals(_front, open) && ReferenceEquals(Rail.Content, open.View))
                    {
                        ShowCue(open);
                    }

                    if (saved.Name != open.Name)
                    {
                        open.Rename(saved.Name);
                        SessionChanged();
                        // Off its page the window shows the Connections page's title and no cue; Show names it on return.
                        if (ReferenceEquals(_front, open) && ReferenceEquals(Rail.Content, open.View))
                        {
                            ShowName(open);
                        }
                    }
                }
            }
        }
        catch (TableProException)
        {
            // The marks stay as they were; the Connections page says what the library could not read.
        }
    }

    private OpenConnection Add(SessionConnection origin) => Add(new OpenConnection(_workbench, origin));

    private OpenConnection Add(OpenConnection open)
    {
        open.View.BindTabs(TitleBarTabs);
        open.StateChanged += (_, _) => UpdateCommands();
        open.Cancelled += async (_, _) => await CloseConnectionAsync(open);
        open.View.CommandsChanged += (_, _) => UpdateCommands();
        open.View.SessionChanged += (_, _) => SessionChanged();
        open.View.EditRequested += async (_, _) => await EditAsync(open);
        open.View.FileAccessRequested += async (_, _) => await AllowFileAccessAsync(open);
        open.View.DatabaseRequested += (_, database) => OpenDatabase(open, database);
        open.View.FileUsed += (_, path) => _workbench.UseFile(path);
        open.View.OpenFilesRequested += async (_, paths) =>
        {
            foreach (var path in paths)
            {
                await OpenAnyFileAsync(path);
            }
        };
        open.View.CommandsChanged += async (_, _) => await OpenWaitingFilesAsync(open);
        open.View.CommandsChanged += async (_, _) => await OpenLinkTargetAsync(open);
        open.View.Host = this;
        _open.Add(open);
        SessionChanged();
        if (IsPrimary)
        {
            var index = Rail.MenuItems.IndexOf(RailSeparator) + _open.Count;
            Rail.MenuItems.Insert(index, open.RailItem);
            UpdateRail();
        }
        else
        {
            // Truncate and Drop waiting for Save are asked about first; Cancel keeps the window and its bar open.
            open.View.Emptied += async (_, _) =>
            {
                if (await open.View.ConfirmPendingAsync(offerSave: true))
                {
                    Close();
                }
            };
        }

        return open;
    }

    private void Select(OpenConnection open)
    {
        if (!ReferenceEquals(Rail.SelectedItem, open.RailItem))
        {
            Rail.SelectedItem = open.RailItem;
        }
        else
        {
            Show(open);
        }
    }

    private void Show(OpenConnection open, bool createQuery = true)
    {
        _front?.View.RememberSelectedTab();
        _front = open;
        if (!ReferenceEquals(Rail.SelectedItem, open.RailItem))
        {
            _choosingRail = true;
            Rail.SelectedItem = open.RailItem;
            _choosingRail = false;
        }

        open.View.ApplyPaneWidth();
        SetContent(open.View);
        ShowName(open);
        TitleBarTabs.Visibility = Visibility.Visible;
        TitleBarPlain.Visibility = Visibility.Collapsed;
        open.View.UpdateTearOut();
        open.View.RestoreSelectedTab();
        // With no tab of its own to select, the tab of the connection left would look chosen and not answer a click.
        if (TitleBarTabs.SelectedItem is TabViewItem other && !ReferenceEquals(TabManager.HolderOf(other), open.View))
        {
            TitleBarTabs.SelectedItem = null;
        }

        if (open.State == ConnectionState.NotConnected)
        {
            _ = open.ConnectAsync();
        }
        else if (createQuery && !open.View.HasTabs)
        {
            open.View.NewQueryTab();
        }

        UpdateCommands();
        SessionChanged();
    }

    // Disconnect asks about held transactions in either window, and about a running query in neither, as Reconnect.
    private async Task CloseConnectionAsync(OpenConnection open)
    {
        if (!IsPrimary)
        {
            await RequestCloseAsync(askAboutRunning: false);
            return;
        }

        var wasShown = false;
        if (!await LetGoAsync(open, keepTabs: false, leaving: () =>
            {
                wasShown = ReferenceEquals(Rail.Content, open.View);
                if (wasShown)
                {
                    open.View.Leave();
                }
            }))
        {
            return;
        }

        _open.Remove(open);
        _linkTargets.Remove(open);
        _drainingLinks.Remove(open);
        Rail.MenuItems.Remove(open.RailItem);
        if (ReferenceEquals(_front, open))
        {
            _front = null;
        }

        SessionChanged();
        UpdateRail();
        if (wasShown)
        {
            ShowHome();
        }
    }
}
