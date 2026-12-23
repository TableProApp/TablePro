using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ACrashReportIsOfferedOnceOnTheNextLaunch(string theme)
    {
        var folder = AppSession.NewDataFolder(theme);
        var crashes = Path.Combine(folder, "crashes");
        Directory.CreateDirectory(crashes);
        File.WriteAllText(
            Path.Combine(crashes, "crash-20261217T000000Z-1.txt"),
            "TablePro 0.0.0\n\nSystem.InvalidOperationException: a test crash\n");

        using (var app = AppSession.Relaunch(folder, theme))
        {
            app.Find("CrashBar");
            app.FindByName("TablePro quit unexpectedly last time");
            app.FindByName("A report of the crash is saved on this computer.");
            Assert.Equal("Show report", app.Find("CrashBarShowReport").Name);
            app.Screenshot("65-crash-report");

            var close = app.Find("CrashBar").FindFirstDescendant(
                condition => condition.ByAutomationId("CloseButton"));
            Assert.NotNull(close);
            close.AsButton().Invoke();
            Assert.True(
                Retry.WhileFalse(
                    () => app.TryFind("CrashBarShowReport") is null or { IsOffscreen: true },
                    AppSession.Wait,
                    throwOnTimeout: false).Success);
            Assert.True(File.Exists(Path.Combine(crashes, "announced")));
        }

        using var again = AppSession.Relaunch(folder, theme);
        Assert.True(again.TryFind("CrashBarShowReport") is null or { IsOffscreen: true });
        again.Screenshot("65-crash-report-gone");
    }
}
