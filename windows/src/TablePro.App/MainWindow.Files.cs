using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// Database and .sql files opened from the File menu, its recent list or a launch.
public sealed partial class MainWindow
{
    // A tab window picks too: a .sql file opens on its own connection, a database file in the primary window.
    public async Task OpenFileAsync()
    {
        var picker = new FileOpenPicker(AppWindow.Id) { SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        foreach (var suffix in _workbench.Engines.SelectMany(engine => engine.FileSuffixes).Distinct())
        {
            picker.FileTypeFilter.Add("." + suffix);
        }

        foreach (var suffix in SqlSuffixes)
        {
            picker.FileTypeFilter.Add(suffix);
        }

        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        if (result is not null)
        {
            await OpenAnyFileAsync(result.Path);
        }
    }

    // As macOS's Open File: a .sql file goes to a query tab, any other file opens as a database.
    internal async Task OpenAnyFileAsync(string path)
    {
        if (SqlSuffixes.Contains(Path.GetExtension(path), StringComparer.OrdinalIgnoreCase))
        {
            await OpenSqlFileAsync(path);
        }
        else if (!IsPrimary)
        {
            _primary.Activate();
            _primary.OpenFile(path);
        }
        else
        {
            OpenFile(path);
        }
    }

    // The front connection's workspace takes the file; with none connected, it waits for the next one to connect.
    internal async Task OpenSqlFileAsync(string path)
    {
        if (!IsPrimary && Workspace is not { IsConnected: true })
        {
            _primary.Activate();
            await _primary.OpenSqlFileAsync(path);
            return;
        }

        var target = Rail.Content is WorkspaceView { IsConnected: true } shown
            ? shown
            : _front?.View is { IsConnected: true } front ? front : null;
        if (target is not null)
        {
            if (_front is { } open && ReferenceEquals(open.View, target) && !ReferenceEquals(Rail.Content, target))
            {
                Select(open);
            }

            await target.OpenSqlFileAsync(path);
            return;
        }

        if (!_waitingFiles.Contains(path, StringComparer.OrdinalIgnoreCase))
        {
            _waitingFiles.Add(path);
        }

        ShowHome();
        _home?.ShowMessage(Strings.Format("SqlFileWaits", Path.GetFileName(path)), InfoBarSeverity.Informational);
    }

    private async Task OpenWaitingFilesAsync(OpenConnection open)
    {
        if (_waitingFiles.Count == 0 || !open.View.IsConnected)
        {
            return;
        }

        var files = _waitingFiles.ToList();
        _waitingFiles.Clear();
        foreach (var file in files)
        {
            await open.View.OpenSqlFileAsync(file);
        }
    }

    // session.json keeps the list, so a change is written as any other session change is.
    private void OnRecentFilesChanged(object? sender, EventArgs e)
    {
        ShowRecentFiles();
        if (IsPrimary)
        {
            SessionChanged();
        }
    }

    // Built again when the list changes, in each window's own menu bar.
    private void ShowRecentFiles()
    {
        MenuOpenRecent.Items.Clear();
        foreach (var path in _workbench.RecentFiles.Paths)
        {
            var item = new MenuFlyoutItem { Text = path };
            ToolTipService.SetToolTip(item, path);
            item.Click += async (_, _) =>
            {
                if (File.Exists(path))
                {
                    await OpenSqlFileAsync(path);
                }
                else
                {
                    _workbench.ForgetFile(path);
                }
            };
            MenuOpenRecent.Items.Add(item);
        }

        if (MenuOpenRecent.Items.Count > 0)
        {
            MenuOpenRecent.Items.Add(new MenuFlyoutSeparator());
        }

        var clear = new MenuFlyoutItem
        {
            Text = Strings.Get("MenuClearRecent"),
            IsEnabled = _workbench.RecentFiles.Paths.Count > 0,
        };
        clear.Click += (_, _) => _workbench.ClearRecentFiles();
        MenuOpenRecent.Items.Add(clear);
    }

    // No engine lets the core tell SQLite from DuckDB by the file's header.
    internal void OpenFile(string path, string? engineId = null)
    {
        if (!Utf8Text.CanEncode(path))
        {
            ShowHome();
            _home?.ShowMessage(Strings.Format("PathNotText", path), InfoBarSeverity.Error);
            return;
        }

        Open(new SessionConnection { FilePath = path, Name = Path.GetFileName(path), EngineId = engineId ?? string.Empty });
    }
}
