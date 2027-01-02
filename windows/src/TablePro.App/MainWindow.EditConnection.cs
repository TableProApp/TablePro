using TablePro.App.ConnectionForm;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// The connection form, for this computer's connections and a team's, and what a save changes in the open windows.
public sealed partial class MainWindow
{
    private async Task EditAsync(OpenConnection open)
    {
        if (open.ConnectionId is not { } id)
        {
            return;
        }

        try
        {
            var snapshot = await _workbench.Library.GetSnapshotAsync();
            if (snapshot.Connections.FirstOrDefault(connection => connection.Id == id) is { } saved)
            {
                ShowForm(saved);
            }
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellAsync(Root, Strings.Get("EditConnectionTitle"), Strings.Error(exception.Error));
        }
    }

    public void EditTeamConnection(TeamConnectionRow row)
    {
        ArgumentNullException.ThrowIfNull(row);
        if (!IsPrimary)
        {
            _primary.Activate();
            _primary.EditTeamConnection(row);
            return;
        }

        _ = EditTeamConnectionAsync(row);
    }

    private void OnTeamLibraryChanged(object? sender, EventArgs e) => MarkTeamRows();

    // The form opens on the copy as the team holds it now, with the passwords the team uses for where it points.
    private async Task EditTeamConnectionAsync(TeamConnectionRow shown)
    {
        var row = _workbench.TeamLibrary.Connection(shown.Origin) ?? shown;
        var key = ConnectionFormWindow.TeamKeys(row);
        if (_forms.TryGetValue(key, out var open))
        {
            open.Activate();
            return;
        }

        var secrets = await _workbench.TeamLibrary.SecretsAsync(row);
        if (_forms.TryGetValue(key, out var opened))
        {
            opened.Activate();
            return;
        }

        var form = new ConnectionFormWindow(_workbench, this, row, secrets);
        _forms[key] = form;
        form.Closed += (_, _) => _forms.Remove(key);
        form.TeamEditCompleted += async (_, result) =>
        {
            if (_home is not null)
            {
                await _home.ShowTeamOutcomeAsync(result.Outcome);
            }
        };
        form.Activate();
    }

    // A draft from a URL goes to the new connection's form, open or not, which then shows what the URL names.
    // One that allows a file access has a form of its own, so it never replaces what the person is typing.
    private void ShowForm(SavedConnection? existing, ConnectionDraft? draft = null, OpenConnection? allowing = null)
    {
        if (!IsPrimary)
        {
            _primary.ShowForm(existing, draft, allowing);
            return;
        }

        var key = allowing is null
            ? ConnectionFormWindow.Keys(existing?.Id)
            : ConnectionFormWindow.FileAccessKeys(allowing.Origin);
        if (_forms.TryGetValue(key, out var shown))
        {
            if (draft is not null && allowing is null)
            {
                shown.ShowDraft(draft);
            }

            shown.Activate();
            return;
        }

        var form = new ConnectionFormWindow(_workbench, this, existing, draft);
        _forms[key] = form;
        form.Closed += (_, _) => _forms.Remove(key);
        form.Completed += async (_, result) => await OnFormCompletedAsync(result, allowing);
        form.Activate();
    }

    private async Task OnFormCompletedAsync(FormResult result, OpenConnection? allowing)
    {
        // The window kept ready for a dragged tab shows what its source showed before the save.
        DropSpare();
        foreach (var each in allowing is null ? [] : OpenedAlone(result.Saved, allowing))
        {
            if (result.Saved.Id is { } saved)
            {
                _workbench.TableMemories.Become(each.Origin, saved);
            }

            each.Become(result.Saved);
            SessionChanged();
        }

        // Each database the connection is open in takes the new name, and with Connect each connects again.
        foreach (var each in _open.Where(item => item.Matches(result.Saved.Id, null)))
        {
            each.Rename(result.Saved.Name);
        }

        if (_front is { } front && ReferenceEquals(Rail.Content, front.View))
        {
            ShowName(front);
        }

        var open = _open.FirstOrDefault(item => item.Matches(result.Saved.Id, null) && item.Database is null);

        // An edited connection that is open connects again with what was saved, and keeps its tabs.
        var reconnecting = result.Connect && open is { State: ConnectionState.Connected or ConnectionState.Failed }
            ? open
            : null;
        if (result.ChangesConnect)
        {
            RestartConnects(result.Saved);
        }

        var crossed = SetSafeMode(result.Saved);
        if (!result.Connect && crossed.Count == 0)
        {
            // A save alone reconnects nothing, so a session still open another way says so.
            ShowOpenDifferently(result.Saved);
            return;
        }

        if (IsHeldAnotherWay(result.Saved))
        {
            await FollowOneWayAsync(result);
            return;
        }

        crossed.RemoveAll(each =>
            ReferenceEquals(each.Open, reconnecting) || each.Open.State != ConnectionState.Connected);
        await ReconnectCrossedAsync(crossed, result.Saved);
        if (!result.Connect)
        {
            return;
        }

        if (reconnecting is not null)
        {
            if (!await LetGoAsync(reconnecting, offerSave: result.Saved.SafeMode != SafeMode.ReadOnly))
            {
                ShowChangesOnConnect(reconnecting, result.Saved);
                return;
            }
        }

        Connect(result.Saved, result.FileKey);
        ShowOpenDifferently(result.Saved);
        await ReconnectDatabasesAsync(result.Saved, [.. crossed.Select(each => each.Open)]);
    }
}
