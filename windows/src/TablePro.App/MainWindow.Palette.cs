using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Model.QuickSwitcher;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// The command palette.
public sealed partial class MainWindow
{
    private void OnCommandPalette(object sender, RoutedEventArgs e) => ShowCommandPalette();

    // Open over this window's Root, toggling off when it is already up, as macOS does. Each window shows its own.
    internal void ShowCommandPalette()
    {
        if (_palette is { IsOpen: true } open)
        {
            open.Dismiss();
            return;
        }

        _frecency ??= new PaletteFrecencyStore(Path.Combine(AppStorage.DataFolder, "quick-switcher.json"));
        var model = new PaletteModel(_front?.ConnectionId ?? Guid.Empty, _frecency);
        var palette = new CommandPalette(Root, model);
        palette.Committed += OnPaletteCommitted;
        palette.Dismissed += (_, _) =>
        {
            _palette = null;
            model.Dispose();
        };
        _palette = palette;
        palette.Show();
        _ = LoadPaletteAsync(model);
    }

    private async Task LoadPaletteAsync(PaletteModel model)
    {
        var items = new List<PaletteItem>();
        if (Workspace is { } workspace)
        {
            try
            {
                items.AddRange(await workspace.BuildPaletteItemsAsync(CancellationToken.None));
            }
            catch (TableProException)
            {
                // The catalog could not be read; the palette still offers connections and commands.
            }
        }

        var snapshot = await _workbench.Library.GetSnapshotAsync();
        _paletteConnections = snapshot.Connections;
        foreach (var saved in snapshot.Connections)
        {
            if (saved.Id is not { } id)
            {
                continue;
            }

            items.Add(new PaletteItem
            {
                FrecencyKey = "connection:" + id,
                Name = saved.Name,
                Kind = PaletteItemKind.Connection,
                Subtitle = _workbench.EngineName(saved.EngineId, saved.RecordedType),
                Payload = id.ToString(),
            });
        }

        items.AddRange(await PastQueryItemsAsync());

        var (commands, invoke) = PaletteCommands.Build(AcceleratedItems());
        _paletteCommands = invoke;
        items.AddRange(commands);

        items.AddRange(PaletteSettings.Build(_workbench.Settings, _workbench.UsageData is not null));

        model.SetItems(items);
    }

    // The front connection's and the shown project's, as the history pane scopes them.
    private async Task<IReadOnlyList<PaletteItem>> PastQueryItemsAsync()
    {
        if (await _workbench.GetHistoryAsync() is not { } history)
        {
            return [];
        }

        // A row opens in the workspace only while it shows; from Connections or Settings it opens its connection first.
        var own = _front is { } front && ReferenceEquals(Workspace, front.View) ? front.ConnectionId : null;
        try
        {
            var found = await history.PastQueriesAsync(own ?? _front?.ConnectionId, _workbench.ActiveProject, QuickOpenIndex.MaxResults);
            return PalettePastQueries.Items(
                found,
                own,
                (connection, database) => database is null ? connection : Strings.Format("PaletteQueryPlace", connection, database));
        }
        catch (TableProException)
        {
            // The history could not be read; the palette still offers everything else.
            return [];
        }
    }

    private void OnPaletteCommitted(object? sender, PaletteCommitEventArgs e)
    {
        switch (e.Item.Kind)
        {
            case PaletteItemKind.Connection when e.Item.Payload is { } id
                && _paletteConnections.FirstOrDefault(saved => string.Equals(saved.Id?.ToString(), id, StringComparison.Ordinal)) is { } connection:
                Connect(connection);
                break;
            case PaletteItemKind.Command when e.Item.Action is { } action && _paletteCommands.TryGetValue(action, out var run):
                run();
                break;
            case PaletteItemKind.History when e.Item.HistoryId is { } id:
                _ = OpenPastQueryAsync(e.Item, id);
                break;
            case PaletteItemKind.Setting when e.Item.Action is { } cardKey:
                ShowSettings();
                PaletteSettings.Show(_primary.Settings(), cardKey);
                break;
            default:
                Workspace?.CommitPalette(e.Item, e.Intent);
                break;
        }
    }

    private async Task OpenPastQueryAsync(PaletteItem item, long id)
    {
        var shown = item.Target is null ? Workspace : null;
        string? sql;
        try
        {
            sql = await _workbench.GetHistoryAsync() is { } history ? await history.GetStatementAsync(id) : null;
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellAsync(Root, Strings.Get("PastQueryGoneTitle"), Strings.Error(exception.Error));
            return;
        }

        if (sql is null)
        {
            await AppLinkDialogs.TellAsync(Root, Strings.Get("PastQueryGoneTitle"), Strings.Get("PastQueryGone"));
        }
        else if (item.Target is { } target)
        {
            await OpenQueryOnAsync(target, sql);
        }
        else
        {
            shown?.OpenQueryIn(sql, item.DatabaseName);
        }
    }

    // The person picked the query, so unlike a link's it opens without asking.
    private async Task OpenQueryOnAsync(PaletteTarget target, string sql)
    {
        if (!IsPrimary)
        {
            _primary.Activate();
            await _primary.OpenQueryOnAsync(target, sql);
            return;
        }

        SavedConnection? saved;
        try
        {
            saved = (await _workbench.Library.GetSnapshotAsync()).Connections.FirstOrDefault(connection => connection.Id == target.ConnectionId);
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellConnectionFailedAsync(Root, Strings.Error(exception.Error));
            return;
        }

        if (saved is null)
        {
            await AppLinkDialogs.TellConnectionFailedAsync(Root, Strings.Format("LinkNoConnection", target.ConnectionId));
            return;
        }

        await QueueLinkTargetAsync(ConnectSaved(saved), new LinkTarget.Query(sql, target.DatabaseName));
    }
}
