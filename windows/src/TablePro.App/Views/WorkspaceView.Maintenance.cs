using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Maintenance the engine offers on the object, planned through the core and run at once under the bar
// (windows 0050): an operation the engine refuses to wrap never lands in the write Save sends.
public sealed partial class WorkspaceView
{
    // An operation that names an object is offered on the kinds it names; one for the whole database is offered from
    // any row, which is how SQLite's whole-file vacuum is reached.
    private static bool AppliesTo(MaintenanceOpInfo info, ObjectEntry entry) =>
        info.Scope switch
        {
            MaintenanceScope.Database => true,
            _ => info.AppliesTo.Contains(entry.Kind),
        };

    private void AddMaintenanceItems(MenuFlyout menu, ObjectEntry entry)
    {
        if (_session is not { IsReadOnly: false } session || _exporting is not null || _savingPending)
        {
            return;
        }

        IReadOnlyList<MaintenanceOpInfo> offered;
        try
        {
            offered = session.MaintenanceOperations();
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the menu was asked for.
            return;
        }

        List<MenuFlyoutItem> items = [];
        foreach (var info in offered.Where(info => AppliesTo(info, entry)))
        {
            items.Add(ObjectMenuItem(
                MaintenanceDialogs.MenuKey(info.Operation),
                Symbol.Refresh,
                async () => await MaintainAsync(entry, info).ConfigureAwait(true)));
        }

        if (items.Count == 0)
        {
            return;
        }

        if (menu.Items.Count > 0)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        var submenu = new MenuFlyoutSubItem { Text = Strings.Get("ObjectMenuMaintenance") };
        foreach (var item in items)
        {
            submenu.Items.Add(item);
        }

        menu.Items.Add(submenu);
    }

    private async Task MaintainAsync(ObjectEntry entry, MaintenanceOpInfo info)
    {
        if (_session is not { IsReadOnly: false } session || _exporting is not null || !Holds(session))
        {
            return;
        }

        // A whole-database run keeps the row's schema: on SQLite it names the attached file the row lives in.
        var wholeDatabase = info.Scope == MaintenanceScope.Database;
        var subject = wholeDatabase ? entry.Schema ?? CurrentDatabase ?? session.Database ?? entry.Name : entry.Name;
        var target = new MaintenanceTargetArg(CurrentDatabase, entry.Schema, wholeDatabase ? null : entry.Name);
        using var plan = await MaintenanceDialogs.AskAsync(this, session, subject, info.Operation, info, target)
            .ConfigureAwait(true);
        if (plan is null || !Holds(session))
        {
            return;
        }

        // Safe Mode's question, asked with the statements, as a save is; Read-only never opened the dialog.
        if (plan.Gate == SaveGate.Confirm)
        {
            var statements = plan.Statements.Select(statement => new PlannedStatement(statement, [])).ToList();
            if (!await RowEditDialogs.ConfirmSaveAsync(this, session.Name, statements).ConfigureAwait(true))
            {
                return;
            }

            if (!Holds(session))
            {
                return;
            }
        }

        // The bar's Stop stops a statement waiting on a lock, and leaving the window stops it too.
        using var running = new CancellationTokenSource();
        _exporting = running;
        ShowExport(InfoBarSeverity.Informational, Strings.Format("MaintenanceRunning", subject), running: true);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        MaintenanceOutcome outcome;
        try
        {
            outcome = await plan.RunAsync(confirmed: true, running.Token).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            await CatalogDialogs.ShowRefusedAsync(this, Strings.Get("MaintenanceFailed"), Strings.Error(exception.Error))
                .ConfigureAwait(true);
            return;
        }
        catch (OperationCanceledException)
        {
            // A statement stopped once sent may have run; what the server keeps is its own.
            if (Holds(session))
            {
                ShowExport(InfoBarSeverity.Informational, Strings.Get("MaintenanceStopped"), running: false);
            }

            return;
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the run waited.
            return;
        }
        finally
        {
            _exporting = null;
            if (ExportBar.Severity == InfoBarSeverity.Informational && !ExportBar.IsClosable)
            {
                ExportBar.IsOpen = false;
            }

            CommandsChanged?.Invoke(this, EventArgs.Empty);
        }

        switch (outcome)
        {
            case MaintenanceOutcome.Done done:
                if (Holds(session) && done.Notes.Count > 0)
                {
                    await MaintenanceDialogs.ShowNotesAsync(this, done.Notes).ConfigureAwait(true);
                }

                break;
            default:
                await MaintenanceDialogs.ShowOutcomeAsync(this, "MaintenanceFailed", outcome).ConfigureAwait(true);
                break;
        }
    }
}
