using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TerminalLifeTests
{
    [Fact]
    public void AShellNeverHearsTheConnection()
    {
        var life = new TerminalLife(client: false);
        life.Started();

        Assert.False(life.Heard(new SessionHealth.Offline()));
        Assert.Equal(TerminalPhase.Running, life.Phase);
        Assert.False(life.CanReopen);
        life.Exited(0);
        Assert.True(life.CanReopen);
    }

    [Fact]
    public void AClientEndsOnceItsConnectionIsOfflineOrFailed()
    {
        var offline = new TerminalLife(client: true);
        offline.Started();
        var failed = new TerminalLife(client: true);
        failed.Started();

        Assert.True(offline.Heard(new SessionHealth.Offline()));
        Assert.True(failed.Heard(new SessionHealth.Failed(FailureCause.Configuration, null)));
        Assert.Equal(TerminalPhase.ConnectionLost, offline.Phase);
        Assert.Equal(TerminalPhase.ConnectionLost, failed.Phase);
    }

    [Fact]
    public void AReconnectStopsAClientStillStarting()
    {
        var life = new TerminalLife(client: true);

        Assert.True(life.Heard(new SessionHealth.Reconnecting(1)));
        Assert.Equal(TerminalPhase.ConnectionLost, life.Phase);
    }

    [Fact]
    public void AClientWaitsThroughAReconnect()
    {
        var life = new TerminalLife(client: true);
        life.Started();

        Assert.False(life.Heard(new SessionHealth.Reconnecting(1)));
        Assert.Equal(TerminalPhase.Running, life.Phase);
    }

    [Fact]
    public void ReopenWaitsUntilTheConnectionIsOnline()
    {
        var life = new TerminalLife(client: true);
        life.Started();
        life.Heard(new SessionHealth.Offline());
        life.Exited(1);

        Assert.Equal(TerminalPhase.ConnectionLost, life.Phase);
        Assert.False(life.CanReopen);
        Assert.False(life.Heard(new SessionHealth.Reconnecting(2)));
        Assert.False(life.CanReopen);
        life.Heard(new SessionHealth.Online());
        Assert.True(life.CanReopen);
    }

    [Fact]
    public void AnEndedClientDoesNotEndAgain()
    {
        var life = new TerminalLife(client: true);
        life.Started();
        life.Exited(0);

        Assert.False(life.Heard(new SessionHealth.Offline()));
        Assert.Equal(TerminalPhase.Exited, life.Phase);
        Assert.Equal(0, life.ExitCode);
    }

    // The core tells a lost SSH session apart from an exit only once the shell has ended.
    [Fact]
    public void AnSshShellSaysItsConnectionWentEvenAfterItsExitAndIgnoresTheDatabase()
    {
        var life = new TerminalLife(client: false);
        life.Started();

        Assert.False(life.Heard(new SessionHealth.Offline()));
        Assert.Equal(TerminalPhase.Running, life.Phase);
        life.Exited(255);
        life.LostConnection();
        Assert.Equal(TerminalPhase.ConnectionLost, life.Phase);
        Assert.Null(life.ExitCode);
        Assert.True(life.CanReopen);

        life.Reopening();
        life.LostConnection();
        Assert.Equal(TerminalPhase.Starting, life.Phase);
    }

    [Fact]
    public void TerminalTabsAreNeverWrittenNorReopened()
    {
        var tabs = new List<SessionTab>
        {
            new() { Kind = TabKind.Query, Title = "Query 1" },
            new() { Kind = TabKind.Terminal, Title = "Terminal" },
        };

        var (kept, selected) = SessionTabs.Persisted(tabs, 1);

        Assert.Single(kept);
        Assert.Equal(TabKind.Query, kept[0].Kind);
        Assert.Equal(0, selected);
    }

    [Fact]
    public void AReconnectKeepsShellsInPlaceAndLeavesClientsOut()
    {
        var tabs = new List<SessionTab>
        {
            new() { Kind = TabKind.Terminal, Title = "psql" },
            new() { Kind = TabKind.Query, Title = "A" },
            new() { Kind = TabKind.Terminal, Title = "Terminal", KeepsRunning = true },
            new() { Kind = TabKind.Definition, Title = "f" },
            new() { Kind = TabKind.Query, Title = "B" },
        };

        var (kept, selected) = SessionTabs.Reconnected(tabs, 2);
        var (afterClient, nearest) = SessionTabs.Reconnected(tabs, 0);

        Assert.Equal(["A", "Terminal", "f", "B"], kept.Select(tab => tab.Title));
        Assert.Equal("Terminal", kept[selected].Title);
        Assert.Equal(0, nearest);
        Assert.Equal("A", afterClient[nearest].Title);
    }

    [Fact]
    public void AClientStartsOnlyOnAnOnlineConnection()
    {
        var client = new TerminalLife(client: true);
        var shell = new TerminalLife(client: false);

        Assert.False(client.CanStart(new SessionHealth.Reconnecting(1)));
        Assert.Equal(TerminalPhase.ConnectionLost, client.Phase);
        Assert.False(client.CanReopen);
        Assert.True(client.CanStart(new SessionHealth.Online()));
        Assert.True(shell.CanStart(new SessionHealth.Offline()));
    }

    // Ctrl+backquote is the window's, outside the keymap, so an editor key the user put there is kept.
    [Fact]
    public void TheTerminalIsOffUntilTurnedOnAndItsKeyTakesNoEditorBinding()
    {
        var overrides = new ShortcutOverrideMap { ["find"] = "ctrl+`" };

        Assert.False(new AppSettings().TerminalEnabled);
        Assert.DoesNotContain(Keymap.Commands, command => command.Action == "newTerminalTab");
        Assert.Equal("ctrl+`", Keymap.NormalizeOverrides(overrides)["find"]);
    }
}
