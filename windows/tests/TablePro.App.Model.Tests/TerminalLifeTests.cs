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
    public void AReconnectLeavesTerminalsOutAndKeepsTheSelectedTab()
    {
        var tabs = new List<SessionTab>
        {
            new() { Kind = TabKind.Terminal, Title = "Terminal" },
            new() { Kind = TabKind.Query, Title = "A" },
            new() { Kind = TabKind.Definition, Title = "f" },
            new() { Kind = TabKind.Query, Title = "B" },
        };

        var (kept, selected) = SessionTabs.Reconnected(tabs, 1);

        Assert.Equal(["A", "f", "B"], kept.Select(tab => tab.Title));
        Assert.Equal("A", kept[selected].Title);
    }

    [Fact]
    public void TheTerminalIsOffUntilTurnedOnAndCtrlBackquoteIsItsKey()
    {
        Assert.False(new AppSettings().TerminalEnabled);
        var command = Assert.Single(Keymap.Commands, command => command.Action == "newTerminalTab");
        Assert.Equal(CommandOwner.Fixed, command.Owner);
        Assert.Equal(KeyChord.Parse("ctrl+`"), command.Default);
        Assert.DoesNotContain(Keymap.Rebindable, command => command.Action == "newTerminalTab");
    }
}
