using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // Signed out, a stored TablePro Sync stays chosen, which is all the form and the list read.
    private static string SyncingDataFolder(string theme)
    {
        var folder = Directory.CreateTempSubdirectory("tablepro-ui-").FullName;
        File.WriteAllText(
            Path.Combine(folder, "settings.json"),
            $$"""{ "theme": "{{theme}}", "setupGuideSeen": true, "sync": { "provider": "tableProSync" } }""");
        return folder;
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AConnectionKeptHereIsMarkedAndLetBackInFromItsForm(string theme)
    {
        using var app = AppSession.Relaunch(SyncingDataFolder(theme), theme);
        var database = AppSession.SampleDatabase(app.DataFolder);
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_sqlite", form), () => app.TryFind("FileBox", form) is not null, form);
        app.Find("FileBox", form).AsTextBox().Text = database;
        app.Find("NameBox", form).AsTextBox().Text = "Kept here";
        app.Find("SaveButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");
        var tree = app.Find("ConnectionTree");

        app.Front();
        app.RightClick(
            app.FindByNamePrefix("Kept here,", tree),
            () => app.TryFindMenuItem("Exclude from TablePro Sync") is not null);
        app.FindMenuItem("Exclude from TablePro Sync").Patterns.Invoke.Pattern.Invoke();
        app.PressDialogButton("Exclude");
        app.FindByNamePrefix("Kept here, Local only", tree);
        app.Screenshot("260-connection-local-only");

        app.Front();
        app.RightClick(
            app.FindByNamePrefix("Kept here, Local only", tree),
            () => app.TryFindMenuItem("Include in TablePro Sync") is not null);
        app.FindMenuItem("Edit...").Patterns.Invoke.Pattern.Invoke();
        var edit = app.WaitForWindow("Edit connection");
        app.Click(app.Find("OptionsExpander", edit), () => app.TryFind("LocalOnlySwitch", edit) is { IsOffscreen: false }, edit);
        var kept = app.Find("LocalOnlySwitch", edit).AsToggleButton();
        Assert.Equal(ToggleState.On, kept.ToggleState);
        app.Screenshot("261-connection-form-local-only", edit);
        kept.Toggle();
        app.Find("SaveButton", edit).AsButton().Invoke();
        app.WaitForClose("Edit connection");

        Assert.True(
            Retry.WhileFalse(
                () => AppSession.Holds(() => tree.FindAllDescendants().Any(element =>
                    element.Properties.Name.TryGetValue(out var name)
                    && name.StartsWith("Kept here,", StringComparison.Ordinal)
                    && !name.Contains("Local only", StringComparison.Ordinal))),
                AppSession.Wait,
                throwOnTimeout: false).Success,
            "The row still says Local only after the form let it back in.");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void LocalOnlyIsNotOfferedWhileSyncIsOff(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Find("HomeItem").AsListBoxItem().Select();
        var tree = app.Find("ConnectionTree");

        app.Front();
        app.RightClick(
            app.FindByNamePrefix("Chinook (Sample),", tree),
            () => app.TryFindMenuItem("Edit...") is not null);
        Assert.Null(app.TryFindMenuItem("Exclude from TablePro Sync"));
        app.FindMenuItem("Edit...").Patterns.Invoke.Pattern.Invoke();
        var edit = app.WaitForWindow("Edit connection");
        app.Click(app.Find("OptionsExpander", edit), () => app.TryFind("TimeoutBox", edit) is { IsOffscreen: false }, edit);
        Assert.Null(app.TryFind("LocalOnlySwitch", edit));
        app.Find("CancelButton", edit).AsButton().Invoke();
        app.WaitForClose("Edit connection");
    }
}
