using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

// Throwaway: pictures of the team encryption screens over made-up teams. Never merge.
public sealed partial class ShellTests
{
    private static AppSession OpenScene(string theme, string scene, bool page = true)
    {
        var app = AppSession.LaunchWithEnvironment(
            AppSession.NewDataFolder(theme),
            theme,
            new Dictionary<string, string> { ["TABLEPRO_SHOT_SCENE"] = scene });
        if (page)
        {
            app.Find("SettingsButton").AsButton().Invoke();
            app.ShowSettingsPage("Sync");
            app.Click(app.Find("SyncTeamKeysCard"), () => app.TryFind("TeamEncryptionCard") is not null);
            Thread.Sleep(1000);
        }

        return app;
    }

    // Every part of a dialog longer than its window.
    private static void ShootDialog(AppSession app, string name)
    {
        Thread.Sleep(1000);
        app.Screenshot(name + "-0");
        var dialog = app.Window.FindAllDescendants(condition => condition.ByClassName("ScrollViewer"))
            .LastOrDefault(each => each.Patterns.Scroll.PatternOrDefault is { } scroll
                && scroll.VerticallyScrollable.ValueOrDefault
                && scroll.VerticalViewSize.ValueOrDefault < 99
                && each.BoundingRectangle.Width < 700);
        if (dialog is null)
        {
            return;
        }

        var pattern = dialog.Patterns.Scroll.Pattern;
        var pages = (int)Math.Ceiling(100 / Math.Max(pattern.VerticalViewSize.Value, 5));
        for (var at = 1; at <= pages; at++)
        {
            pattern.SetScrollPercent(-1, Math.Min(100, at * 100.0 / pages));
            Thread.Sleep(400);
            app.Screenshot($"{name}-{at}");
        }
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TeamShotTurnOn(string theme)
    {
        foreach (var (scene, name) in new[] { ("blocked", "blockers"), ("people", "people") })
        {
            using var app = OpenScene(theme, scene);
            app.Screenshot("team-01-off");
            app.Click(app.Find("TeamEncryptionTurnOn"), () => app.TryFind("CloseButton") is not null);
            ShootDialog(app, scene == "blocked" ? "team-02-" + name : "team-03-" + name);
            app.CloseDialog();
        }
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TeamShotDecide(string theme)
    {
        using var app = OpenScene(theme, "decide");
        app.Screenshot("team-04-needs-answers");
        app.Click(app.Find("TeamEncryptionReview"), () => app.TryFind("TeamDecisionRemove") is not null);
        ShootDialog(app, "team-05-keep-or-remove");
        app.CloseDialog();
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TeamShotStates(string theme)
    {
        foreach (var (scene, name) in new[]
        {
            ("running", "team-06-running"),
            ("paused", "team-07-paused"),
            ("failed", "team-08-failed"),
            ("stalled", "team-09-stalled"),
            ("sealed", "team-10-sealed"),
            ("member-waiting", "team-11-member-waiting"),
            ("member-confirm", "team-13-member-confirm"),
        })
        {
            using var app = OpenScene(theme, scene);
            app.Screenshot(name);
        }
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TeamShotLists(string theme)
    {
        foreach (var (scene, name) in new[] { ("member-waiting", "team-12-member-waiting"), ("member-confirm", "team-14-member-confirm") })
        {
            using var app = OpenScene(theme, scene, page: false);
            Thread.Sleep(3000);
            app.Screenshot(name + "-connections-empty");
            app.OpenSampleFromHelp();
            app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Saved queries") is not null);
            app.Click(app.FindMenuItem("Saved queries"), () => app.TryFind("TeamLibraryTeam") is not null);
            Thread.Sleep(1000);
            app.Screenshot(name + "-saved-queries");
            app.Click(app.Find("HomeItem"), () => app.TryFind("ConnectionTree") is { IsOffscreen: false });
            Thread.Sleep(1000);
            app.Screenshot(name + "-connections");
        }
    }
}
