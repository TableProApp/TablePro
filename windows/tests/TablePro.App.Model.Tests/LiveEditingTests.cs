using TablePro.Editor.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class LiveEditingTests
{
    private const string Team = QueryMoveFixture.Acme;

    private static readonly LivePhase Together = new LivePhase.Together();

    private readonly QueryMoveFixture _teams = new();

    [Theory]
    [InlineData("SELECT 1", "SELECT 1", null)]
    [InlineData("SELECT 1", "SELECT 12", "8-0+2")]
    [InlineData("aaa", "aa", "2-1+")]
    [InlineData("", "a", "0-0+a")]
    [InlineData("a\U0001F600b", "a\U0001F601b", "1-2+\U0001F601")]
    [InlineData("\U0001F600", "\U0001FA00", "0-2+\U0001FA00")]
    public void ADifferenceIsOneReplacementThatCutsNoCharacter(string old, string next, string? expected)
    {
        var edits = LiveQuerySession.Difference(old, next);

        Assert.Equal(expected, edits is [var edit] ? $"{edit.Offset}-{edit.RemovedLength}+{edit.Text}" : null);
    }

    [Fact]
    public void WhatKeepsThePersonFromGoingOnComesFirst()
    {
        var far = new LivePerson("acct-ana", "s-1", 0, [], Uncompared: true);
        var state = new LiveState(new LivePhase.Together())
        {
            Conflict = true,
            Undecided = true,
            SendingStopped = true,
            TooLong = true,
            NotStored = "sync.state_io",
            People = [far, far with { Session = "s-2" }],
            Unconfirmed = true,
        };
        var read = new LiveReading { HasMovedText = true, HasChangedWhileAway = true };

        var stopped = state with { Phase = new LivePhase.Stopped("sync.live.behind", CanJoinAgain: true) };
        Assert.Equal(new LiveNotice.Stopped("sync.live.behind", HadJoined: false), LiveNotice.Of(stopped, read));
        Assert.IsType<LiveNotice.Conflict>(LiveNotice.Of(state, read));
        state = state with { Conflict = false };
        Assert.IsType<LiveNotice.OlderKey>(LiveNotice.Of(state, read));
        state = state with { Undecided = false };
        Assert.IsType<LiveNotice.TextMoved>(LiveNotice.Of(state, read));
        read = read with { HasMovedText = false };
        Assert.IsType<LiveNotice.SendingStopped>(LiveNotice.Of(state, read));
        state = state with { SendingStopped = false };
        Assert.IsType<LiveNotice.TooLong>(LiveNotice.Of(state, read));
        state = state with { TooLong = false };
        Assert.IsType<LiveNotice.NotStored>(LiveNotice.Of(state, read));
        state = state with { NotStored = null };
        Assert.IsType<LiveNotice.ChangedWhileAway>(LiveNotice.Of(state, read));
        read = read with { HasChangedWhileAway = false };
        Assert.Equal(new LiveNotice.Uncompared(["acct-ana"]), LiveNotice.Of(state, read));
        state = state with { People = [] };
        Assert.IsType<LiveNotice.Unconfirmed>(LiveNotice.Of(state, read));
        Assert.Null(LiveNotice.Of(state, read with { HasReadUnconfirmed = true }));
    }

    [Fact]
    public async Task WhoCameAndWentIsSaidAtMostOnceInTenSeconds()
    {
        var clock = new TestClock();
        var said = new List<string>();
        var announcer = new LivePeopleAnnouncer(
            (_, people) => said.Add(string.Join(',', people)),
            (joined, left) => said.Add($"+{string.Join(',', joined)} -{string.Join(',', left)}"), clock);

        announcer.Follow(Together, new Dictionary<string, string> { ["a"] = "Ana" });
        Assert.Equal(["Ana"], said);
        announcer.Follow(Together, new Dictionary<string, string> { ["a"] = "Ana", ["b"] = "Ben" });
        announcer.Follow(Together, new Dictionary<string, string> { ["b"] = "Ben", ["c"] = "Cam" });
        Assert.Equal(["Ana", "+Ben -"], said);

        clock.Pass(LivePeopleAnnouncer.Interval);
        await WaitAsync(() => said.Count == 3);

        Assert.Equal("+Cam -Ana", said[2]);
    }

    [Fact]
    public void WhereItStandsIsSaidWhenThatChanges()
    {
        var said = new List<string>();
        var announcer = new LivePeopleAnnouncer(
            (phase, people) => said.Add($"{phase.GetType().Name} {string.Join(',', people)}"),
            (joined, left) => said.Add($"+{string.Join(',', joined)} -{string.Join(',', left)}"),
            new TestClock());
        var ben = new Dictionary<string, string> { ["b"] = "Ben" };
        var nobody = new Dictionary<string, string>();

        announcer.Follow(new LivePhase.CatchingUp(), nobody);
        Assert.Empty(said);
        announcer.Follow(Together, ben);
        announcer.Follow(new LivePhase.Offline(), ben);
        // Offline he only went quiet.
        announcer.Follow(new LivePhase.Offline(), nobody);
        announcer.Follow(new LivePhase.CatchingUp(), nobody);
        announcer.Follow(Together, nobody);
        Assert.Equal(["Together Ben", "Offline Ben", "Together "], said);

        announcer.Follow(new LivePhase.Stopped("sync.live.split", CanJoinAgain: true), nobody);
        Assert.Equal(3, said.Count);
        announcer.Follow(Together, nobody);
        announcer.Forget();
        announcer.Follow(Together, nobody);
        Assert.Equal(5, said.Count);

        announcer.Forget();
        announcer.Follow(Together, new Dictionary<string, string> { ["b"] = "Ben", ["a"] = "Ana" });
        Assert.Equal("Together Ana,Ben", said[^1]);
    }

    [Fact]
    public async Task OnlyTextThatCantGoOutIsOfferedAndItStaysUntilItIsDiscarded()
    {
        var lowered = new UnsentLiveText(Team, "Q-1", "SELECT 1 -- mine", LiveTextBlock.ReadOnly);
        _teams.Calls.UnsentLive.Add(lowered);
        _teams.Calls.UnsentLive.Add(new UnsentLiveText(Team, "Q-2", "SELECT 2", null));
        await _teams.Library.RefreshAsync();
        Assert.Equal([lowered], _teams.Library.KeptLiveTexts);

        _teams.Calls.Fails["discard"] = SyncErrors.Of("sync.state_io");
        Assert.Equal("sync.state_io", (await _teams.Library.DiscardLiveTextAsync(lowered))?.Code);
        Assert.Equal([lowered], _teams.Library.KeptLiveTexts);

        Assert.Null(await _teams.Library.DiscardLiveTextAsync(lowered));
        Assert.Empty(_teams.Library.KeptLiveTexts);
    }

    [Fact]
    public async Task ALiveReadThatFailsLeavesTheLibraryAsItWas()
    {
        _teams.Calls.Fails["unsent live"] = SyncErrors.Of("sync.state_io");

        await _teams.Library.RefreshAsync();

        Assert.Null(_teams.Library.LoadFailure);
        Assert.Equal(2, _teams.Library.Teams.Count);
    }

    [Fact]
    public async Task SignOutAsksAboutTextThatNeverReachedTheOthers()
    {
        _teams.Calls.UnsentLive.Add(new UnsentLiveText(Team, "Q-1", "SELECT 1", null));
        TeamSignOutQuestion? asked = null;

        var proceed = await TeamSignOut.SettleUnsentAsync(_teams.Calls, _teams.Calls.Owner!, question =>
        {
            asked = question;
            return Task.FromResult(TeamSignOutAnswer.Cancel);
        });

        Assert.False(proceed);
        Assert.Equal(1, asked!.LiveTexts);
        // An upload sends none of it.
        Assert.False(asked.CanUpload);
    }

    [Fact]
    public async Task SignOutNamesALostTeamsEditsAndTheTypedText()
    {
        _teams.Calls.Unsent.Add(new UnsentTeamEdit("lost", new TeamItemRef(TeamItemKind.Connection, "C-1"), "Shop",
            false, UnsentTeamEditState.Refused, "sync.team_library.unknown_team"));
        _teams.Calls.UnsentLive.Add(new UnsentLiveText(Team, "Q-1", "SELECT 1", null));
        TeamSignOutQuestion? asked = null;

        await TeamSignOut.SettleUnsentAsync(_teams.Calls, _teams.Calls.Owner!, question =>
        {
            asked = question;
            return Task.FromResult(TeamSignOutAnswer.Cancel);
        });

        Assert.Equal(["Shop"], asked!.Names!);
        Assert.Equal((true, false, 1), (asked.AreLost, asked.CanUpload, asked.LiveTexts));
    }

    [Fact]
    public async Task SignOutAsksWhenTheTextsCouldNotBeListed()
    {
        _teams.Calls.Fails["unsent live"] = SyncErrors.Of("sync.state_io");
        TeamSignOutQuestion? asked = null;

        await TeamSignOut.SettleUnsentAsync(_teams.Calls, _teams.Calls.Owner!, question =>
        {
            asked = question;
            return Task.FromResult(TeamSignOutAnswer.Discard);
        });

        Assert.Null(asked!.LiveTexts);
    }

    private static async Task WaitAsync(Func<bool> done)
    {
        for (var tries = 0; tries < 200 && !done(); tries++)
        {
            await Task.Delay(10);
        }
    }
}
