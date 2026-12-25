using FlaUI.Core.AutomationElements;
using FlaUI.Core.Input;
using FlaUI.Core.WindowsAPI;
using TablePro.Testing;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // The figure's copy once let the failure out of its click, which ended the app.
    [Theory]
    [MemberData(nameof(Themes))]
    public void ACopyWhileAnotherAppHoldsTheClipboardSaysSoAndTheAppStays(string theme)
    {
        const string Failure = "Another app is holding the clipboard. Copy again.";
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Track", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 0, value => value.Length > 0);
        app.Click(CellOf(grid, 0, 0));
        using (Keyboard.Pressing(VirtualKeyShort.SHIFT))
        {
            Keyboard.Type(VirtualKeyShort.DOWN);
        }

        AppSession.WaitForText(app.Find("SelectionSummary"), text => text.Contains("Count: 2", StringComparison.Ordinal));
        app.Click(app.Find("SelectionSummary"), () => app.TryFind("SummaryCountValue") is not null);
        using (var held = HeldClipboard.Hold())
        {
            Assert.True(held.IsHeld);
            app.FindByName("Copy Count").AsButton().Invoke();
            Assert.Equal(Failure, AppSession.WaitForText(app.Find("TableStatus"), text => text == Failure));
        }

        Keyboard.Type(VirtualKeyShort.ESCAPE);
        app.Click(app.Find("TableStructureItem"), () => app.TryFind("StructureDdlItem") is { IsOffscreen: false });
        app.Click(app.Find("StructureDdlItem"), () => app.TryFind("CopyDdlButton") is { IsOffscreen: false, IsEnabled: true });
        using (var held = HeldClipboard.Hold())
        {
            Assert.True(held.IsHeld);
            app.Find("CopyDdlButton").AsButton().Invoke();
            Assert.Equal(Failure, AppSession.TextOf(app.Find("CopyFailed")));
        }

        app.Screenshot("396-copy-failed");
    }
}
