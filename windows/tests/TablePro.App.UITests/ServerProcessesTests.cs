using System.Globalization;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;
using TablePro.Testing;

namespace TablePro.App.UITests;

// Database > Server processes: the list, the question Terminate asks and a statement cancelled from it.
public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ARunningStatementIsListedAndCancelledFromTheServerProcessesTab(string theme)
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows PostgreSQL fixture.");
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_postgres", form), () => app.TryFind("HostBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = "PostgreSQL processes";
        app.Find("HostBox", form).AsTextBox().Text = "127.0.0.1";
        app.Find("PortBox", form).AsTextBox().Text = SshTestEnvironment.DatabasePort.ToString(CultureInfo.InvariantCulture);
        app.Find("UserBox", form).AsTextBox().Text = "tablepro_ssh";
        app.Find("DatabaseBox", form).AsTextBox().Text = "tablepro_ssh";
        app.Find("PasswordInput", form).Patterns.Value.Pattern.SetValue(SshTestEnvironment.DatabasePassword);
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");
        app.FindByName("ssh_proof", app.Find("ObjectTree"));

        // A second session, so the list is not empty once the first is ended.
        app.TypeInto("Query 1", "SELECT 1");
        app.Chord(() => app.TryFind("ResultsGrid") is not null, VirtualKeyShort.CONTROL, VirtualKeyShort.ENTER);
        app.Chord(
            () => app.Find("Tabs").FindFirstDescendant(condition => condition.ByName("Query 2")) is not null,
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.KEY_T);

        // A SELECT runs through a cursor, so the server would list its FETCH.
        app.TypeInto("Query 2", "DO $$ BEGIN PERFORM pg_sleep(120); END $$");
        app.Chord(() => app.Find("StopButton").IsEnabled, VirtualKeyShort.CONTROL, VirtualKeyShort.ENTER);

        app.Click(app.Find("DatabaseMenu"), () => app.TryFindMenuItem("Server processes") is not null);
        app.Click(app.FindMenuItem("Server processes"), () => app.TryFind("ProcessesGrid") is not null);
        var grid = app.Find("ProcessesGrid");
        Assert.False(app.Find("ProcessesTerminateButton").IsEnabled);

        // Nor does the focus that a key moves to the grid pick a session.
        var statement = app.Find("ProcessesQueryText");
        statement.Focus();
        app.Chord(() => !statement.Properties.HasKeyboardFocus.ValueOrDefault, VirtualKeyShort.SHIFT, VirtualKeyShort.TAB);
        Assert.True(AppSession.Holds(() => !app.Find("ProcessesTerminateButton").IsEnabled));
        var row = -1;
        Assert.True(Retry.WhileFalse(
            () => (row = RowHolding(grid, "pg_sleep(120)")) >= 0, AppSession.Wait, throwOnTimeout: false).Success);
        app.Click(
            grid.Patterns.Grid.Pattern.GetItem(row, 0),
            () => app.TryFind("ProcessesCancelButton") is { IsEnabled: true });
        Assert.Contains("pg_sleep(120)", app.Find("ProcessesQueryText").AsTextBox().Text, StringComparison.Ordinal);
        app.Screenshot("390-server-processes");
        var listed = RowText(grid, row);
        Assert.True(
            Retry.WhileTrue(() => RowText(grid, row) == listed, AppSession.Wait, throwOnTimeout: false).Success,
            "The timer read no list.");

        app.Find("ProcessesTerminateButton").AsButton().Invoke();
        Assert.Contains(
            "pg_terminate_backend",
            AppSession.WaitForText(app.Find("ProcessesQuestionStatement"), text => text.Length > 0),
            StringComparison.Ordinal);
        app.Screenshot("391-terminate-session-question");
        app.CloseDialog();
        Assert.True(Retry.WhileTrue(
            () => app.TryFind("ProcessesQuestionStatement") is not null, AppSession.Wait, throwOnTimeout: false).Success);

        app.Find("ProcessesCancelButton").AsButton().Invoke();
        app.FindByNamePrefix("Cancelled the query of session", app.Find("ProcessesNotice"));
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("ProcessesCancelButton") is { IsEnabled: false }
                && app.TryFind("ProcessesTerminateButton") is { IsEnabled: true },
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Screenshot("392-query-cancelled");

        app.Find("ProcessesTerminateButton").AsButton().Invoke();
        AppSession.WaitForText(app.Find("ProcessesQuestionStatement"), text => text.Length > 0);
        app.PressDialogButton();
        app.FindByNamePrefix("Terminated session", app.Find("ProcessesNotice"));
        Assert.False(app.Find("ProcessesTerminateButton").IsEnabled);

        // The grid's focus cell now lies on another session, which coming back to it does not pick.
        app.Find("ProcessesRefreshButton").Focus();
        app.Find("ProcessesGrid").Focus();
        Assert.True(AppSession.Holds(() => !app.Find("ProcessesTerminateButton").IsEnabled));
    }

    private static string RowText(AutomationElement grid, int row) => string.Join(
        '\t',
        Enumerable.Range(0, grid.Patterns.Grid.Pattern.ColumnCount.Value).Select(column => AppSession.Cell(grid, row, column)));

    private static int RowHolding(AutomationElement grid, string text)
    {
        var cells = grid.Patterns.Grid.Pattern;
        for (var row = 0; row < cells.RowCount.Value; row++)
        {
            for (var column = 0; column < cells.ColumnCount.Value; column++)
            {
                if (AppSession.Cell(grid, row, column).Contains(text, StringComparison.Ordinal))
                {
                    return row;
                }
            }
        }

        return -1;
    }
}
