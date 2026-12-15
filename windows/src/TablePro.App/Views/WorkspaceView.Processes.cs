using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The server's own sessions from the Database menu, acted on through a plan the core gates and runs once
// (windows 0051).
public sealed partial class WorkspaceView
{
    // The list is a read, so a read-only connection still shows it; the dialog disables running there.
    public bool CanShowProcesses
    {
        get
        {
            if (_session is not { } session || _exporting is not null || _savingPending)
            {
                return false;
            }

            try
            {
                return session.ServerProcessActions().Count > 0;
            }
            catch (ObjectDisposedException)
            {
                // The window let go of its session while the menu was asked for.
                return false;
            }
        }
    }

    public async Task ShowProcessesAsync()
    {
        if (_session is not { } session || !CanShowProcesses)
        {
            return;
        }

        while (Holds(session))
        {
            ProcessActionPlan? plan;
            try
            {
                plan = await ProcessDialogs.PickAsync(this, session).ConfigureAwait(true);
            }
            catch (ObjectDisposedException)
            {
                return;
            }

            if (plan is null)
            {
                return;
            }

            using (plan)
            {
                if (!Holds(session) || _exporting is not null)
                {
                    return;
                }

                // Safe Mode's question, asked with the statement, as a maintenance run's is; Read-only never
                // enabled Run.
                if (plan.Gate == SaveGate.Confirm
                    && !await RowEditDialogs.ConfirmSaveAsync(
                            this,
                            session.Name,
                            [new PlannedStatement(plan.Statement, [])])
                        .ConfigureAwait(true))
                {
                    return;
                }

                if (!Holds(session))
                {
                    return;
                }

                using var running = new CancellationTokenSource();
                _exporting = running;
                var runningKey = plan.Action == ProcessAction.Cancel
                    ? "ProcessRunningCancel"
                    : "ProcessRunningTerminate";
                ShowExport(InfoBarSeverity.Informational, Strings.Format(runningKey, plan.Id), running: true);
                CommandsChanged?.Invoke(this, EventArgs.Empty);
                ProcessOutcome outcome;
                try
                {
                    outcome = await plan.RunAsync(confirmed: true, running.Token).ConfigureAwait(true);
                }
                catch (TableProException exception)
                {
                    await CatalogDialogs.ShowRefusedAsync(
                            this,
                            Strings.Get("ProcessFailed"),
                            Strings.Error(exception.Error))
                        .ConfigureAwait(true);
                    return;
                }
                catch (OperationCanceledException)
                {
                    // A statement stopped once sent may have run; what the server keeps is its own.
                    if (Holds(session))
                    {
                        ShowExport(InfoBarSeverity.Informational, Strings.Get("ProcessStopped"), running: false);
                    }

                    return;
                }
                catch (ObjectDisposedException)
                {
                    // The window let go of its session while the action ran.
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

                if (outcome is ProcessOutcome.Done)
                {
                    // The list reads again, so the session's new state shows.
                    continue;
                }

                await ProcessDialogs.ShowOutcomeAsync(this, "ProcessFailed", outcome).ConfigureAwait(true);
                return;
            }
        }
    }
}
