using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Allowing a connection's SQL to reach other files.
public sealed partial class MainWindow
{
    // With no saved connection of the person's to hold the choice, a new one to the file starts with it on.
    private async Task AllowFileAccessAsync(OpenConnection open)
    {
        if (open.ConnectionId is not { } id)
        {
            if (open.Session is { FilePath: { } path } session && _workbench.Engine(session.EngineId) is { } engine)
            {
                ShowForm(null, ConnectionDraft.AllowingFileAccess(path, engine, session.SafeMode), open);
            }

            return;
        }

        SavedConnection saved;
        string? refused = null;
        try
        {
            while (true)
            {
                var snapshot = await _workbench.Library.GetSnapshotAsync();
                if (snapshot.Connections.FirstOrDefault(connection => connection.Id == id) is not { } stored)
                {
                    return;
                }

                // Turned down for the file it still names, so it opens no DuckDB file here and asking again would not end.
                if (stored.Database == refused)
                {
                    await AppLinkDialogs.TellAsync(
                        Root, Strings.Get("AllowFileAccessFailedTitle"), Strings.Get("Error_storage_connection_file_moved"));
                    return;
                }

                if (!await ConfirmFileAccessAsync(stored))
                {
                    return;
                }

                // The person allows one file, so a connection edited to another while the question showed asks again.
                if (await _workbench.Library.AllowFileAccessAsync(id, stored.Database) is { } allowed)
                {
                    saved = allowed;
                    break;
                }

                refused = stored.Database;
            }
        }
        catch (TableProException exception)
        {
            await AppLinkDialogs.TellAsync(
                Root, Strings.Get("AllowFileAccessFailedTitle"), Strings.Error(exception.Error));
            return;
        }

        _workbench.NotifyLibraryChanged();
        _primary.ShowOpenDifferently(saved);
        await ReconnectAsync(open);
    }

    private async Task<bool> ConfirmFileAccessAsync(SavedConnection connection)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = Strings.Get("AllowFileAccessTitle"),
            Content = new TextBlock
            {
                Text = Strings.Format("AllowFileAccessText", connection.Name, connection.Database),
                TextWrapping = TextWrapping.Wrap,
            },
            PrimaryButtonText = Strings.Get("AllowFileAccessConfirm"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, Root) == ContentDialogResult.Primary;
    }
}
