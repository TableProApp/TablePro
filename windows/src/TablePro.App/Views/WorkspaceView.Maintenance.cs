using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Maintenance the engine offers on the object, planned through the core and run at once under the bar
// (windows 0050): an operation the engine refuses to wrap never lands in the write Save sends.
public sealed partial class WorkspaceView
{
    private async Task MaintainAsync(ObjectEntry entry, MaintenanceOpInfo info)
    {
        if (_session is not { IsReadOnly: false } session || _activity.IsBusy || !Holds(session))
        {
            return;
        }

        // A whole-database run keeps the row's schema: on SQLite it names the attached file the row lives in.
        var wholeDatabase = info.Scope == MaintenanceScope.Database;
        var subject = wholeDatabase ? entry.Schema ?? _database.Current ?? session.Database ?? entry.Name : entry.Name;
        var target = new MaintenanceTargetArg(_database.Current, entry.Schema, wholeDatabase ? null : entry.Name);
        using var plan = await MaintenanceDialogs.AskAsync(this, session, subject, info.Operation, info, target)
            .ConfigureAwait(true);
        if (plan is null || !Holds(session))
        {
            return;
        }

        // Safe Mode's question, asked with the statements; Read-only never opened the dialog.
        if (plan.Gate == SaveGate.Confirm)
        {
            var statements = plan.Statements.Select(statement => new PlannedStatement(statement, [])).ToList();
            var title = MaintenanceDialogs.Title(info.Operation, subject);
            if (!await RowEditDialogs.ConfirmRunAsync(this, title, session.Name, statements).ConfigureAwait(true))
            {
                return;
            }

            if (!Holds(session))
            {
                return;
            }
        }

        if (_activity.TryBegin() is not { } run)
        {
            return;
        }

        // The bar's Stop stops a statement waiting on a lock, and leaving the window stops it too.
        using var running = run;
        Activity.ShowRunning(Strings.Format("MaintenanceRunning", subject));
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
                Activity.ShowEnded(InfoBarSeverity.Informational, Strings.Get("MaintenanceStopped"));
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
            Activity.CloseIfRunning();
            running.Dispose();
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
