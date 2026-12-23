using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Export database and Import SQL file, as the Linux app has them: the core writes the dump and runs the file
// (core/docs/decisions/0011-sql-dump-and-import-in-process.md), one at a time with the window's exports.
public sealed partial class WorkspaceView
{
    // Read again each time, since a Safe Mode saved meanwhile changes what an import may do.
    private SqlTransfer Transfer =>
        _session is { } session && !_activity.IsBusy ? session.Transfer : SqlTransfer.None;

    public bool CanExportDatabase => Transfer.Dumps;

    public bool CanImportSqlFile => Transfer.Imports;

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

        // The file can make, change and drop anything, so the tree and every table tab read the catalog again; a
        // tab keeps its edits, as after its own Refresh.
        await RefreshAsync().ConfigureAwait(true);
        foreach (var view in TableViews())
        {
            if (_tabManager.FindByContent(view) is not null)
            {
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
}
