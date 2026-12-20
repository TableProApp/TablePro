using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void AStatementKeptFromAnotherFileOffersToAllowItAndReconnects(string theme)
    {
        using var app = AppSession.Launch(theme);
        var csv = Path.Combine(app.DataFolder, "rates.csv");
        File.WriteAllText(csv, "code,rate\nVND,25000\n");
        var statement = $"SELECT rate FROM '{csv}';";
        ConnectNewDuckDb(app, "Rates");

        app.TypeInto("Query 1", statement);
        app.Chord(
            () => app.TryFind("AllowFileAccessButton") is { IsOffscreen: false },
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        app.Screenshot("270-file-access-refused");
        app.Find("AllowFileAccessButton").AsButton().Invoke();
        app.PressDialogButton("Allow and reconnect");
        Assert.True(
            Retry.WhileFalse(
                () => app.TryFind("AllowFileAccessButton") is null or { IsOffscreen: true },
                AppSession.Wait,
                throwOnTimeout: false).Success,
            "The refusal still shows after the connection was allowed.");
        Assert.Equal(statement, AppSession.EditorText(app.FindEditor("Query 1")).TrimEnd('\r', '\n'));
        app.TypeInto("Query 1", statement);
        app.Chord(() => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: 1", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL, VirtualKeyShort.ENTER);
        Assert.Equal("25000", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "25000"));

        var edit = EditFromHome(app, "Rates,");
        app.Click(app.Find("OptionsExpander", edit), () => app.TryFind("FileAccessSwitch", edit) is { IsOffscreen: false }, edit);
        Assert.Equal(ToggleState.On, app.Find("FileAccessSwitch", edit).AsToggleButton().ToggleState);
        app.Screenshot("271-connection-form-file-access", edit);
        app.Find("CancelButton", edit).AsButton().Invoke();
        app.WaitForClose("Edit connection");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void FileAccessTakenBackWaitsForAReconnectAndSaysSo(string theme)
    {
        using var app = AppSession.Launch(theme);
        ConnectNewDuckDb(app, "Rates");
        bool SaysItWaits() => app.TryFind("ChangesBar") is { IsOffscreen: false };

        var allow = EditFromHome(app, "Rates,");
        ToggleFileAccessAndSave(app, allow);
        app.Find("Rail_Rates").AsListBoxItem().Select();
        Assert.True(Retry.WhileFalse(SaysItWaits, AppSession.Wait, throwOnTimeout: false).Success, "Allowing said nothing.");
        Reconnect(app);
        Assert.True(Retry.WhileTrue(SaysItWaits, AppSession.Wait, throwOnTimeout: false).Success, "The reconnect changed nothing.");
        app.FindEditor("Query 1");

        ToggleFileAccessAndSave(app, EditFromHome(app, "Rates,"));
        var rename = EditFromHome(app, "Rates,");
        app.Find("NameBox", rename).AsTextBox().Text = "Exchange";
        app.Find("SaveButton", rename).AsButton().Invoke();
        app.WaitForClose("Edit connection");
        app.Find("Rail_Rates").AsListBoxItem().Select();
        Assert.True(
            Retry.WhileFalse(SaysItWaits, AppSession.Wait, throwOnTimeout: false).Success,
            "A rename hid that the session still reaches other files.");
        app.Screenshot("272-file-access-waits-for-a-reconnect");
    }

    private static void ToggleFileAccessAndSave(AppSession app, Window edit)
    {
        app.Click(app.Find("OptionsExpander", edit), () => app.TryFind("FileAccessSwitch", edit) is { IsOffscreen: false }, edit);
        app.Find("FileAccessSwitch", edit).AsToggleButton().Toggle();
        app.Find("SaveButton", edit).AsButton().Invoke();
        app.WaitForClose("Edit connection");
    }

    private static Window EditFromHome(AppSession app, string prefix)
    {
        app.Find("HomeItem").AsListBoxItem().Select();
        app.Front();
        app.RightClick(
            app.FindByNamePrefix(prefix, app.Find("ConnectionTree")),
            () => app.TryFindMenuItem("Edit...") is not null);
        app.FindMenuItem("Edit...").Patterns.Invoke.Pattern.Invoke();
        return app.WaitForWindow("Edit connection");
    }

    private static void ConnectNewDuckDb(AppSession app, string name)
    {
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_duckdb", form), () => app.TryFind("FileBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = name;
        app.Click(app.Find("NewFileButton", form), () => SaveDialog(app, form) is not null, form);
        SaveInFileDialog(app, form, Path.Combine(app.DataFolder, "rates.duckdb"));
        var file = app.Find("FileBox", form).AsTextBox();
        Assert.True(
            Retry.WhileFalse(() => Path.GetFileName(file.Text) == "rates.duckdb", AppSession.Wait, throwOnTimeout: false).Success,
            "The form shows " + file.Text);
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");
        app.Find("ObjectTree");
    }
}
