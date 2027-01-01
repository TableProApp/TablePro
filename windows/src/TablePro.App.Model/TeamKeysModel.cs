using TablePro.Interop;

namespace TablePro.App.Model;

// A team as Team Library reads it, with this account's role there, null until the server named it; owners and admins
// manage its keys. A vault's page asks about the vault's own key the same way, and words it as the vault's.
public sealed record KeysTeam(string Id, string? Name, TeamRole? Role, bool InVault = false, bool Paused = false)
{
    public bool ManagesKeys => Role is TeamRole.Owner or TeamRole.Admin;

    public bool IsOwner => Role == TeamRole.Owner;

    // An ended plan starts nothing new, and what protects a key it has still goes.
    public bool StartsKeys => IsOwner && !Paused;

    public static KeysTeam Of(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        return new KeysTeam(team.TeamId, team.TeamName ?? team.Name, team.Role, Paused: team.Paused);
    }
}

// What the team key's status row says and offers, in order of precedence: an ended or stopped key says so first.
public enum TeamKeyStatus
{
    Ended,

    // A newer key is one only a newer TablePro reads, so no key action is offered.
    UpdateNeeded,
    StoppedCatchUp,
    RestoreWait,
    RestartHeld,

    // A newer key waits here until this person compares someone's changed keys.
    NewestWaits,
    NoKeys,

    // This computer has not read the team's roster yet, or has the key's version but not yet who holds it, so no key
    // action is offered.
    ReadingKeys,
    NoHolderLeft,
    AwaitingConfirmation,

    // This account waits while it is the team's only owner or admin, so a holder must be made an admin first.
    AwaitingAnotherAdmin,
    RotationDue,
    Holder,
}

public enum TeamMemberAction
{
    Confirm,
    CompareAgain,
    CompareKeyChange,
}

public enum TeamKeyNoticeKind
{
    KeysChanged,
    RecoveryKeyReplaced,
    Restarted,
    RestartHeld,
    SupersededWrap,
    Conflict,
}

// Account names the member a notice is about, or the restart's signer.
public sealed record TeamKeyNotice(string Id, TeamKeyNoticeKind Kind, string? Account);

public enum TeamKeysWork
{
    Creating,
    Confirming,
    Comparing,
    Accepting,
    Rotating,
    Restarting,
    AcceptingRestart,
    Dismissing,
}

// One keys pass for every team a page shows: a call while one runs joins it, so several teams the computer has not read
// cost one pass. Everything runs on the UI thread.
public sealed class SharedKeysPass(Func<Task<ITeamCalls>> calls)
{
    private Task? _running;

    public Task RunAsync()
    {
        if (_running is not { IsCompleted: false })
        {
            _running = RunOnceAsync();
        }

        return _running;
    }

    private async Task RunOnceAsync()
    {
        var team = await calls().ConfigureAwait(true);
        await team.SyncKeysNowAsync().ConfigureAwait(true);
    }
}

// One team's keys (core ADR 0056, Pins and Teams), ported from the macOS app's TeamKeysModel and TeamKeysPresentation.
// Every action reads again after it ends, since a refusal such as create_only means the state moved on. Everything runs
// on the UI thread.
public sealed class TeamKeysModel
{
    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly StepUpRetry _stepUp;
    private readonly SharedKeysPass _pass;
    private readonly RecentCheck _check;
    // A load still out when a newer one starts lands nowhere.
    private int _generation;

    public TeamKeysModel(KeysTeam team, Func<Task<ITeamCalls>> calls, StepUpRetry stepUp, SharedKeysPass? pass = null)
    {
        ArgumentNullException.ThrowIfNull(team);
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(stepUp);
        Team = team;
        _calls = calls;
        _stepUp = stepUp;
        _pass = pass ?? new SharedKeysPass(calls);
        _check = new RecentCheck(() => Changed?.Invoke(this, EventArgs.Empty));
    }

    public event EventHandler? Changed;

    public KeysTeam Team { get; }

    public TeamKeys? Snapshot { get; private set; }

    public IReadOnlyList<TeamKeyNotice> Notices { get; private set; } = [];

    // The team's secrets someone who left could read before they left, to change on the servers they sign in to.
    public IReadOnlyList<CredentialToRotate> ToRotate { get; private set; } = [];

    public CoreError? LoadFailure { get; private set; }

    public bool CheckedJustNow => _check.IsShown;

    public TeamKeysWork? Work { get; private set; }

    // What the last action met.
    public CoreError? Failure { get; private set; }

    public TeamKeyStatus? Status => Snapshot is { } snapshot ? StatusOf(snapshot, Team) : null;

    public bool CanWrapCurrentVersion => Snapshot is { } snapshot && CanWrap(snapshot, Team);

    public static TeamKeyStatus StatusOf(TeamKeys snapshot, KeysTeam team)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        ArgumentNullException.ThrowIfNull(team);
        switch (snapshot.State)
        {
            case TeamKeyState.Ended:
                return TeamKeyStatus.Ended;
            case TeamKeyState.Stopped:
                return snapshot.StoppedCause switch
                {
                    StopCause.RestartHeld => TeamKeyStatus.RestartHeld,
                    StopCause.RestoreWait => TeamKeyStatus.RestoreWait,
                    _ => TeamKeyStatus.StoppedCatchUp,
                };
        }

        if (snapshot.NeedsUpdate)
        {
            return TeamKeyStatus.UpdateNeeded;
        }

        if (snapshot.NextVersionWaitsFor is not null)
        {
            return TeamKeyStatus.NewestWaits;
        }

        // Before the roster is read, no version can mean a team with no key or one this computer has not pulled yet.
        if (!snapshot.RosterKnown)
        {
            return TeamKeyStatus.ReadingKeys;
        }

        if (snapshot.Version is null)
        {
            return TeamKeyStatus.NoKeys;
        }

        // A restart now would replace a key the account may hold (E2E W12).
        if (!snapshot.HoldersKnown)
        {
            return TeamKeyStatus.ReadingKeys;
        }

        // Only an owner restarts, and only while no one on the roster holds the key.
        if (!snapshot.Holder && !snapshot.Members.Any(member => member.Holder))
        {
            return TeamKeyStatus.NoHolderLeft;
        }

        if (!snapshot.Holder)
        {
            return snapshot.SoleConfirmer ? TeamKeyStatus.AwaitingAnotherAdmin : TeamKeyStatus.AwaitingConfirmation;
        }

        return snapshot.RotationDue ? TeamKeyStatus.RotationDue : TeamKeyStatus.Holder;
    }

    // Wrapping the current version is a write under the team key, so a stopped computer and a non-holder confirm no one,
    // and neither does one whose version isn't the newest.
    public static bool CanWrap(TeamKeys snapshot, KeysTeam team)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        ArgumentNullException.ThrowIfNull(team);
        return team.ManagesKeys && snapshot.State == TeamKeyState.Ok && snapshot.Holder && snapshot.Version is not null
            && !snapshot.NeedsUpdate && snapshot.NextVersionWaitsFor is null;
    }

    public TeamMemberAction? ActionFor(MemberKeys member)
    {
        ArgumentNullException.ThrowIfNull(member);
        if (member.IsSelf || Snapshot is not { } snapshot)
        {
            return null;
        }

        return member.Status switch
        {
            MemberKeyStatus.Alert => TeamMemberAction.CompareKeyChange,
            MemberKeyStatus.WordsDiffer => TeamMemberAction.CompareAgain,
            MemberKeyStatus.AwaitingConfirmation when CanWrap(snapshot, Team) => TeamMemberAction.Confirm,
            _ => null,
        };
    }

    // An owner restarts to those who could take a wrap; a member under a key-change alert takes none until accepted.
    public IReadOnlyList<MemberKeys> RestartCandidates => Snapshot is { } snapshot
        ? [.. snapshot.Members.Where(member =>
            !member.IsSelf && member.Status is MemberKeyStatus.AwaitingConfirmation or MemberKeyStatus.Holder)]
        : [];

    public IReadOnlyList<MemberKeys> RestartWaitsForKeyChange => Snapshot is { } snapshot
        ? [.. snapshot.Members.Where(member => !member.IsSelf && member.Status == MemberKeyStatus.Alert)]
        : [];

    public IReadOnlyList<MemberKeys> RestartWaitsForWords => Snapshot is { } snapshot
        ? [.. snapshot.Members.Where(member => !member.IsSelf && member.Status == MemberKeyStatus.WordsDiffer)]
        : [];

    // A rotation that is due waits for these members, who hold the key: this version can't read their newest keys, or
    // this computer can't prove they still should get the next one, as after a recovery (core ADR 0108).
    public IReadOnlyList<MemberKeys> RotationWaitsFor => Snapshot is { } snapshot && Status == TeamKeyStatus.RotationDue
        ? [.. snapshot.Members.Where(member =>
            !member.IsSelf
            && member.Holder
            && member.Status is MemberKeyStatus.UpdateNeeded or MemberKeyStatus.AwaitingConfirmation)]
        : [];

    public IReadOnlyList<MemberKeys> RotationWaitsForConfirming =>
        [.. RotationWaitsFor.Where(member => member.Status == MemberKeyStatus.AwaitingConfirmation)];

    // The newest key hangs on this person's new keys, so they are compared, never only accepted.
    public bool MustCompare(string account) => Snapshot?.NextVersionWaitsFor?.Person.Account == account;

    // Confirming a stopped device again rotates, which waits for the newest key too.
    public bool CanConfirmAgain(StoppedDevice device)
    {
        ArgumentNullException.ThrowIfNull(device);
        return device.CanReconfirm && Snapshot is { NeedsUpdate: false, NextVersionWaitsFor: null };
    }

    public MemberKeys? Member(string account) => Snapshot?.Members.FirstOrDefault(member => member.Account == account);

    public async Task LoadAsync()
    {
        var generation = ++_generation;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            var snapshot = await calls.GetTeamKeysAsync(Team.Id).ConfigureAwait(true);
            if (generation != _generation)
            {
                return;
            }

            Snapshot = snapshot;
            LoadFailure = null;
            try
            {
                var notices = await calls.GetKeyNoticesAsync().ConfigureAwait(true);
                if (generation == _generation)
                {
                    Notices = NoticesFor(notices, Team.Id, snapshot);
                    if (Team.InVault)
                    {
                        // The page's note about the key says these.
                        Notices = [.. Notices.Where(notice =>
                            notice.Kind is not (TeamKeyNoticeKind.RestartHeld or TeamKeyNoticeKind.Conflict))];
                    }
                }
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is not null)
            {
                // The notices stay as they were until the next read.
            }

            try
            {
                var toRotate = await calls.GetCredentialsToRotateAsync(Team.Id).ConfigureAwait(true);
                if (generation == _generation)
                {
                    ToRotate = toRotate;
                }
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is not null)
            {
                // The list stays as it was until the next read.
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation == _generation)
            {
                LoadFailure = error;
            }
        }

        if (generation == _generation)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // As the page shows the team: what this computer holds, then the page's one pass while it has not read the team, as
    // right after the web portal made it, so the page offers no key action the core would refuse (E2E O5). A pass that
    // fails says why as a failed load.
    public async Task RefreshAsync()
    {
        await LoadAsync().ConfigureAwait(true);
        if (Snapshot is { RosterKnown: false })
        {
            await CheckAgainAsync().ConfigureAwait(true);
        }
    }

    public async Task CheckAgainAsync()
    {
        _check.Clear();
        try
        {
            await _pass.RunAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            LoadFailure = error;
            Changed?.Invoke(this, EventArgs.Empty);
            return;
        }

        await LoadAsync().ConfigureAwait(true);
        if (LoadFailure is null && Status == TeamKeyStatus.UpdateNeeded)
        {
            _ = _check.ShowAsync();
        }
    }

    // The notices about this team and its members; a stopped or ended team key shows in the status instead.
    public static IReadOnlyList<TeamKeyNotice> NoticesFor(IReadOnlyList<KeyNotice> notices, string team, TeamKeys? snapshot)
    {
        ArgumentNullException.ThrowIfNull(notices);
        bool Known(string account) => snapshot?.Members.Any(member => member.Account == account) == true;
        return
        [
            .. notices.Select(notice => notice.Kind switch
            {
                KeyNoticeKind.KeysChanged changed when Known(changed.Account) =>
                    new TeamKeyNotice(notice.Id, TeamKeyNoticeKind.KeysChanged, changed.Account),
                KeyNoticeKind.RecoveryKeyReplaced replaced when Known(replaced.Account) =>
                    new TeamKeyNotice(notice.Id, TeamKeyNoticeKind.RecoveryKeyReplaced, replaced.Account),
                KeyNoticeKind.TeamKeyRestarted restarted when restarted.Team == team =>
                    new TeamKeyNotice(notice.Id, TeamKeyNoticeKind.Restarted, null),
                KeyNoticeKind.RestartHeld held when held.Team == team =>
                    new TeamKeyNotice(notice.Id, TeamKeyNoticeKind.RestartHeld, held.Signer),
                KeyNoticeKind.SupersededWrap superseded when superseded.Team == team =>
                    new TeamKeyNotice(notice.Id, TeamKeyNoticeKind.SupersededWrap, null),
                KeyNoticeKind.Conflict conflict when conflict.Scope == team =>
                    new TeamKeyNotice(notice.Id, TeamKeyNoticeKind.Conflict, null),
                _ => null,
            }).OfType<TeamKeyNotice>(),
        ];
    }

    public Task<bool> CreateKeysAsync() =>
        PerformAsync(TeamKeysWork.Creating, calls => calls.CreateTeamKeysAsync(Team.Id));

    // The keys the words on screen stand for are the only ones confirmed: the core refuses if this computer has others by
    // now. Whoever can't share the team key only settles their own comparison, as
    // everyone does for a person who is gone.
    public Task<bool> ConfirmAsync(MemberKeys member, KeyFingerprint shown, bool gone = false)
    {
        ArgumentNullException.ThrowIfNull(member);
        ArgumentNullException.ThrowIfNull(shown);
        var shares = CanWrapCurrentVersion && !gone;
        return PerformAsync(TeamKeysWork.Confirming, async calls =>
        {
            await calls.WordsComparedAsync(member.Account, shown.IdentityKey, member.ShownAs).ConfigureAwait(true);
            if (shares)
            {
                await calls.ConfirmMemberAsync(Team.Id, member.Account, member.ShownAs).ConfigureAwait(true);
            }
        });
    }

    public Task<bool> WordsDifferAsync(string account, KeyFingerprint shown)
    {
        ArgumentNullException.ThrowIfNull(shown);
        return PerformAsync(
            TeamKeysWork.Comparing,
            calls => calls.AccountWordsDifferAsync(account, shown.IdentityKey));
    }

    // Accepting is this computer's pin; an owner or admin then wraps the current version to the new key.
    public Task<bool> AcceptKeyChangeAsync(
        MemberKeys member,
        string offeredIdentityKey,
        bool compared,
        bool gone = false)
    {
        ArgumentNullException.ThrowIfNull(member);
        var reconfirms = CanWrapCurrentVersion && !gone;
        return PerformAsync(TeamKeysWork.Accepting, async calls =>
        {
            await calls.AcceptKeyChangeAsync(member.Account, offeredIdentityKey, compared, member.ShownAs).ConfigureAwait(true);
            if (reconfirms)
            {
                await calls.ConfirmMemberAsync(Team.Id, member.Account, member.ShownAs).ConfigureAwait(true);
            }
        });
    }

    public Task<bool> RotateAsync(IReadOnlyList<string> without) =>
        PerformAsync(TeamKeysWork.Rotating, calls => calls.RotateTeamKeyAsync(Team.Id, without));

    public Task<bool> RestartAsync(IReadOnlyList<string> confirming) =>
        PerformAsync(TeamKeysWork.Restarting, calls => calls.RestartTeamKeyAsync(Team.Id, confirming));

    public Task<bool> AcceptRestartAsync(string signerIdentityKey) =>
        PerformAsync(TeamKeysWork.AcceptingRestart, calls => calls.AcceptTeamRestartAsync(Team.Id, signerIdentityKey));

    public Task<bool> DismissAsync(TeamKeyNotice notice)
    {
        ArgumentNullException.ThrowIfNull(notice);
        return PerformAsync(TeamKeysWork.Dismissing, calls => calls.DismissKeyNoticeAsync(notice.Id));
    }

    private async Task<bool> PerformAsync(TeamKeysWork work, Func<ITeamCalls, Task> call)
    {
        if (Work is not null)
        {
            return false;
        }

        Work = work;
        Failure = null;
        Changed?.Invoke(this, EventArgs.Empty);
        var done = false;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            await _stepUp.RunAsync(() => call(calls)).ConfigureAwait(true);
            done = true;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            // A sign-in page the person closed says nothing.
            if (error.Code != KeyErrors.Cancelled.Code)
            {
                Failure = error;
            }
        }
        finally
        {
            Work = null;
        }

        await LoadAsync().ConfigureAwait(true);
        return done;
    }
}
