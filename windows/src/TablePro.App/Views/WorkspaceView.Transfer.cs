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
        _session is { } session && _exporting is null ? session.Transfer : SqlTransfer.None;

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

        var plan = DumpPlan.For(layout, database ?? CurrentDatabase, session.Name, schemas, schema);
        if (await DumpDialog.AskAsync(this, plan).ConfigureAwait(true) is not { } request
            || _exporting is not null
            || !Holds(session))
        {
            return;
        }

        using var exporting = new CancellationTokenSource();
        var name = Path.GetFileName(request.Path);
        _exporting = exporting;
        ShowExport(InfoBarSeverity.Informational, Strings.Format("ExportRunning", name), running: true);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        // Reported on this thread, so the bar counts the tables as they go.
        var progress = new Progress<DumpProgress>(written => ShowDumpProgress(name, written));
        DumpReport? report = null;
        try
        {
            report = await session.DumpDatabaseAsync(
                    request.Scope, request.Data, request.Path, request.Gzip, progress, exporting.Token)
                .ConfigureAwait(true);
            ShowExport(InfoBarSeverity.Success, Strings.Plural("DumpDone", report.Tables, report.Tables, name), running: false);
        }
        catch (OperationCanceledException)
        {
            ShowExport(InfoBarSeverity.Informational, Strings.Get("DumpStopped"), running: false);
        }
        catch (TableProException exception)
        {
            ShowExport(InfoBarSeverity.Error, Strings.Error(exception.Error), running: false);
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the dump ran.
            ExportBar.IsOpen = false;
        }
        finally
        {
            _exporting = null;
            CommandsChanged?.Invoke(this, EventArgs.Empty);
        }

        if (report is not null && DumpDialog.Warnings(report) is { Count: > 0 } warnings)
        {
            await DumpDialog.ShowWarningsAsync(this, warnings).ConfigureAwait(true);
        }
    }

    // Only the text and the bar change, so Narrator is not read the bar again for every table.
    private void ShowDumpProgress(string name, DumpProgress progress)
    {
        if (_exporting is null || !ExportBar.IsOpen || progress.TablesTotal <= 0)
        {
            return;
        }

        var rows = Strings.Plural("DumpRows", progress.Rows, progress.Rows);
        ExportBar.Message = Strings.Plural(
            "DumpRunningTables", progress.TablesTotal, name, progress.TablesDone, progress.TablesTotal, rows);
        ExportProgress.IsIndeterminate = false;
        ExportProgress.Maximum = progress.TablesTotal;
        ExportProgress.Value = Math.Min(progress.TablesDone, progress.TablesTotal);
    }

    // database names the database the file runs in where the server's databases are the catalog's schemas; null runs
    // it in the one the window shows.
    public async Task ImportSqlFileAsync(string? database = null)
    {
        if (_session is not { } session || !CanImportSqlFile || WindowDialogs.IsOpen(XamlRoot))
        {
            return;
        }

        if (await PickSqlFileAsync().ConfigureAwait(true) is not { } path || _exporting is not null || !Holds(session))
        {
            return;
        }

        var transfer = session.Transfer;
        if (!transfer.Imports)
        {
            return;
        }

        var target = session.Layout == DatabaseLayout.AsSchemas ? database ?? CurrentDatabase : null;
        // The window's bar and its catalog changes wait while the file runs, and leaving the window stops it.
        var importing = new CancellationTokenSource();
        _exporting = importing;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SqlImportSummary? summary;
        try
        {
            summary = await SqlImportDialog.RunAsync(
                    this, session, path, FileSize(path), target, transfer, importing.Token)
                .ConfigureAwait(true);
        }
        finally
        {
            _exporting = null;
            importing.Dispose();
            CommandsChanged?.Invoke(this, EventArgs.Empty);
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
            if (Tabs.TabItems.OfType<TabViewItem>().Any(item => ReferenceEquals(item.Content, view)))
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

    // A database row exports and imports that database; a schema row exports its schema. A file connection's lone
    // schema imports too, since its folders are the whole database.
    private void AddTransferItems(MenuFlyout menu, string schema, bool schemaRow)
    {
        if (_session is not { } session)
        {
            return;
        }

        var transfer = Transfer;
        var asDatabase = session.Layout == DatabaseLayout.AsSchemas;
        List<MenuFlyoutItem> items = [];
        if (transfer.Dumps)
        {
            var picked = !asDatabase && schemaRow && session.Layout == DatabaseLayout.WithSchemas ? schema : null;
            items.Add(ObjectMenuItem(
                "ObjectMenuExportDatabase",
                Symbol.Download,
                async () => await ExportDatabaseAsync(picked, asDatabase ? schema : null).ConfigureAwait(true)));
        }

        if (transfer.Imports && (asDatabase || session.Layout == DatabaseLayout.OneDatabase))
        {
            items.Add(ObjectMenuItem(
                "ObjectMenuImportSqlFile",
                Symbol.Import,
                async () => await ImportSqlFileAsync(asDatabase ? schema : null).ConfigureAwait(true)));
        }

        if (items.Count > 0 && menu.Items.Count > 0)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        foreach (var item in items)
        {
            menu.Items.Add(item);
        }
    }
}
