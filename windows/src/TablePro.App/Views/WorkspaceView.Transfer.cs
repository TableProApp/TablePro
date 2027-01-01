using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Export database, Import SQL file, Back up database and Restore database, as the Linux app has them: the core does
// the work (core/docs/decisions/0011-sql-dump-and-import-in-process.md, core/docs/drivers/sqlite.md), one at a time
// with the window's exports.
public sealed partial class WorkspaceView
{
    // Read again each time, since a Safe Mode saved meanwhile changes what an import may do.
    private SqlTransfer Transfer =>
        _session is { } session && !_activity.IsBusy ? session.Transfer : SqlTransfer.None;

    public bool CanExportDatabase => Transfer.Dumps;

    public bool CanImportSqlFile => Transfer.Imports;

    private DatabaseEngine? SessionEngine => _session is { } session ? _workbench.Engine(session.EngineId) : null;

    private bool BacksUpToFile => SessionEngine is { BacksUpToFile: true };

    public bool CanBackUpDatabase => _session is not null && !_activity.IsBusy && BacksUpToFile;

    public bool CanRestoreDatabase =>
        _session is { IsReadOnly: false } session
        && session.SafeMode != SafeMode.ReadOnly
        && !_activity.IsBusy
        && BacksUpToFile;

    public async Task BackUpDatabaseAsync()
    {
        if (_session is not { } session || !CanBackUpDatabase || SessionEngine is not { } engine || WindowDialogs.IsOpen(XamlRoot))
        {
            return;
        }

        var suggested = FileBackupPlan.FileName(
            session.FilePath,
            session.Name,
            engine,
            DateOnly.FromDateTime(DateTime.Now),
            Strings.Get("DumpFileFallback"));
        if (await PickBackupSavePathAsync(suggested, engine).ConfigureAwait(true) is not { } path
            || !Holds(session)
            || _activity.TryBegin() is not { } run)
        {
            return;
        }

        using var backingUp = run;
        var name = Path.GetFileName(path);
        Activity.ShowRunning(Strings.Format("BackupRunning", name));
        try
        {
            await session.BackUpFileAsync(path, backingUp.Token).ConfigureAwait(true);
            Activity.ShowEnded(InfoBarSeverity.Success, Strings.Format("BackupDone", name));
        }
        catch (OperationCanceledException)
        {
            Activity.ShowEnded(InfoBarSeverity.Informational, Strings.Get("BackupStopped"));
        }
        catch (TableProException exception)
        {
            var message = FileBackupPlan.BackupErrorKey(exception.Error, path) is { } key
                ? Strings.Format(key, path)
                : Strings.Error(exception.Error);
            Activity.ShowEnded(InfoBarSeverity.Error, message);
        }
        catch (ObjectDisposedException)
        {
            Activity.Close();
        }
    }

    public async Task RestoreDatabaseAsync()
    {
        if (_session is not { } session || !CanRestoreDatabase || SessionEngine is not { } engine || WindowDialogs.IsOpen(XamlRoot))
        {
            return;
        }

        if (await PickBackupOpenPathAsync(engine).ConfigureAwait(true) is not { } path
            || !Holds(session)
            || !CanRestoreDatabase)
        {
            return;
        }

        var name = Path.GetFileName(path);
        if (!await ConfirmRestoreAsync(session, name).ConfigureAwait(true)
            || !Holds(session)
            || !CanRestoreDatabase
            || _activity.TryBegin() is not { } run)
        {
            return;
        }

        using var restoring = run;
        Activity.ShowRunning(Strings.Format("RestoreRunning", name));
        try
        {
            await _tabManager.RestoreAsync(() => session.RestoreFromFileAsync(path, restoring.Token), _pending)
                .ConfigureAwait(true);
            Activity.ShowEnded(InfoBarSeverity.Success, Strings.Format("RestoreDone", name));
        }
        catch (OperationCanceledException)
        {
            Activity.ShowEnded(InfoBarSeverity.Informational, Strings.Get("RestoreStopped"));
            return;
        }
        catch (TableProException exception)
        {
            var message = FileBackupPlan.RestoreErrorKey(exception.Error, path) is { } key
                ? Strings.Format(key, path)
                : Strings.Error(exception.Error);
            Activity.ShowEnded(InfoBarSeverity.Error, message);
            return;
        }
        catch (ObjectDisposedException)
        {
            Activity.Close();
            return;
        }
        finally
        {
            restoring.Dispose();
        }

        if (Holds(session))
        {
            await ReadEverythingAgainAsync().ConfigureAwait(true);
        }
    }

    // schema picks one schema where the database's schemas are its own; database names a database where the server's
    // databases are the catalog's schemas. Neither: the database the window shows.
    public async Task ExportDatabaseAsync(string? schema = null, string? database = null)
    {
        if (_session is not { } session || !CanExportDatabase)
        {
            return;
        }

        var layout = session.Layout;
        IReadOnlyList<SchemaEntry> schemas = [];
        if (layout == DatabaseLayout.WithSchemas)
        {
            try
            {
                schemas = await session.GetSchemasAsync().ConfigureAwait(true);
            }
            catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
            {
                // A read that fails leaves the whole database as the only choice, as on Linux.
            }
        }

        if (!Holds(session))
        {
            return;
        }

        var plan = DumpPlan.For(layout, database ?? _database.Current, session.Name, schemas, schema);
        if (await DumpDialog.AskAsync(this, plan).ConfigureAwait(true) is not { } request
            || !Holds(session)
            || _activity.TryBegin() is not { } run)
        {
            return;
        }

        using var exporting = run;
        var name = Path.GetFileName(request.Path);
        Activity.ShowRunning(Strings.Format("ExportRunning", name));
        // Reported on this thread, so the bar counts the tables as they go.
        var progress = new Progress<DumpProgress>(written => Activity.ShowDump(name, written));
        DumpReport? report = null;
        try
        {
            report = await session.DumpDatabaseAsync(
                    request.Scope, request.Data, request.Path, request.Gzip, progress, exporting.Token)
                .ConfigureAwait(true);
            Activity.ShowEnded(InfoBarSeverity.Success, Strings.Plural("DumpDone", report.Tables, report.Tables, name));
        }
        catch (OperationCanceledException)
        {
            Activity.ShowEnded(InfoBarSeverity.Informational, Strings.Get("DumpStopped"));
        }
        catch (TableProException exception)
        {
            Activity.ShowEnded(InfoBarSeverity.Error, Strings.Error(exception.Error));
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the dump ran.
            Activity.Close();
        }
        finally
        {
            exporting.Dispose();
        }

        if (report is not null && DumpDialog.Warnings(report) is { Count: > 0 } warnings)
        {
            await DumpDialog.ShowWarningsAsync(this, warnings).ConfigureAwait(true);
        }
    }

    // database names the database the file runs in where the server's databases are the catalog's schemas; null runs
    // it in the one the window shows.
    public async Task ImportSqlFileAsync(string? database = null)
    {
        if (_session is not { } session || !CanImportSqlFile || WindowDialogs.IsOpen(XamlRoot))
        {
            return;
        }

        if (await PickSqlFileAsync().ConfigureAwait(true) is not { } path || !Holds(session))
        {
            return;
        }

        var transfer = session.Transfer;
        if (!transfer.Imports)
        {
            return;
        }

        var target = session.Layout == DatabaseLayout.AsSchemas ? database ?? _database.Current : null;
        if (_activity.TryBegin() is not { } run)
        {
            return;
        }

        // The window's bar and its catalog changes wait while the file runs, and leaving the window stops it.
        using var importing = run;
        SqlImportSummary? summary;
        try
        {
            summary = await SqlImportDialog.RunAsync(
                    this, session, path, FileSize(path), target, transfer, importing.Token)
                .ConfigureAwait(true);
        }
        finally
        {
            importing.Dispose();
        }

        if (summary is not { MayHaveChanged: true } || !Holds(session))
        {
            return;
        }

        await ReadEverythingAgainAsync().ConfigureAwait(true);
    }

    // A SQL file or a restore can change anything, so the tree and every table tab read the catalog again. A tab with
    // edits asks about them first, and comes forward so that the question is over its own rows; a restore left none.
    private async Task ReadEverythingAgainAsync()
    {
        await RefreshAsync().ConfigureAwait(true);
        foreach (var view in TableViews())
        {
            if (_tabManager.FindByContent(view) is { } item)
            {
                if (view.Model.HasUnsavedChanges)
                {
                    _tabManager.SelectedItem = item;
                }

                await view.ForgetCatalogAsync().ConfigureAwait(true);
                await view.RefreshRowsAsync().ConfigureAwait(true);
            }
        }
    }

    // Zero where the size cannot be read, which leaves the bar running without an end.
    private static long FileSize(string path)
    {
        try
        {
            return new FileInfo(path).Length;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return 0;
        }
    }

    // The picker belongs to the window the workspace is in, which a tab window has its own of.
    private async Task<string?> PickSqlFileAsync()
    {
        if (XamlRoot is not { } root)
        {
            return null;
        }

        var picker = new FileOpenPicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
        };
        foreach (var extension in SqlImportForm.Extensions)
        {
            picker.FileTypeFilter.Add(extension);
        }

        var result = await picker.PickSingleFileAsync();
        return result?.Path;
    }

    private async Task<string?> PickBackupSavePathAsync(string fileName, DatabaseEngine engine)
    {
        if (XamlRoot is not { } root)
        {
            return null;
        }

        var picker = new FileSavePicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = fileName,
            DefaultFileExtension = Path.GetExtension(fileName),
        };
        picker.FileTypeChoices.Add(engine.DisplayName, [.. FileBackupPlan.Extensions(engine)]);
        var result = await picker.PickSaveFileAsync();
        return result?.Path;
    }

    private async Task<string?> PickBackupOpenPathAsync(DatabaseEngine engine)
    {
        if (XamlRoot is not { } root)
        {
            return null;
        }

        var picker = new FileOpenPicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
        };
        foreach (var extension in FileBackupPlan.OpenFilter(engine))
        {
            picker.FileTypeFilter.Add(extension);
        }

        var result = await picker.PickSingleFileAsync();
        return result?.Path;
    }

    // The whole path, since a connection's name can be that of several files.
    private async Task<bool> ConfirmRestoreAsync(DatabaseSession session, string backup)
    {
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(RestoreText(Strings.Format("RestoreConfirmBody", session.FilePath ?? session.Name, backup)));
        var discarded = FileBackupPlan.RestoreDiscardKeys(_tabManager.HasDatabaseChanges, !_pending.IsEmpty);
        if (discarded.Count > 0)
        {
            content.Children.Add(RestoreText(Strings.Sentences([.. discarded.Select(key => Strings.Get(key))])));
        }

        return await WindowDialogs.ShowAsync(
            new ContentDialog
            {
                RequestedTheme = ActualTheme,
                Title = Strings.Format("RestoreConfirmTitle", session.Name),
                Content = content,
                PrimaryButtonText = Strings.Get("RestoreConfirmAction"),
                CloseButtonText = Strings.Get("Cancel"),
                DefaultButton = ContentDialogButton.Close,
            },
            this).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    private static TextBlock RestoreText(string text) =>
        new() { Text = text, TextWrapping = Microsoft.UI.Xaml.TextWrapping.Wrap };
}
