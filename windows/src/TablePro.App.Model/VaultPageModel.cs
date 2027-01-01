using TablePro.Interop;

namespace TablePro.App.Model;

public enum VaultWork
{
    Renaming,
    ChangingRole,
    Removing,
    Leaving,
    Deleting,
    CreatingKey,
}

// What the last action met. Person is who it was about.
public sealed record VaultFailure(VaultWork Work, VaultPerson? Person, CoreError Error);

// The question before someone is taken out. Risk is set when that may lose what is in the vault.
public sealed record VaultRemoval(VaultMember Member, VaultRemovalRisk? Risk);

// The question before this person leaves. Unsent counts the edits here that would never go out.
public sealed record VaultLeaving(int Unsent, bool OnlyHolder);

// One vault's page: who is in it, its key on this computer and what this person may change (core ADR 0160, 0163), ported
// from the macOS app's VaultPageModel. Everything runs on the UI thread.
public sealed class VaultPageModel
{
    public const string KeyAtRisk = "sync.vault_key_at_risk";

    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly TeamVaultsModel _vaults;
    private readonly StepUpRetry _stepUp;
    private readonly Func<int> _unsent;
    private readonly Func<KeysTeam, TeamKeysModel> _makeKeys;
    // A load still out when a newer one starts lands nowhere.
    private int _generation;
    private bool _changedInFlow;

    public VaultPageModel(
        VaultTeam team,
        string vaultId,
        TeamVaultsModel vaults,
        Func<Task<ITeamCalls>> calls,
        StepUpRetry stepUp,
        Func<int> unsent,
        Func<KeysTeam, TeamKeysModel>? makeKeys = null)
    {
        ArgumentNullException.ThrowIfNull(team);
        ArgumentException.ThrowIfNullOrEmpty(vaultId);
        ArgumentNullException.ThrowIfNull(vaults);
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(stepUp);
        ArgumentNullException.ThrowIfNull(unsent);
        Team = team;
        VaultId = vaultId;
        _vaults = vaults;
        _calls = calls;
        _stepUp = stepUp;
        _unsent = unsent;
        _makeKeys = makeKeys ?? (keys => new TeamKeysModel(keys, calls, stepUp));
        Show(vaults.Vault(team.Id, vaultId));
    }

    public event EventHandler? Changed;

    public VaultTeam Team { get; }

    public string VaultId { get; }

    public TeamVault? Vault { get; private set; }

    // Its name, with a number while another vault of the team has that name too.
    public string Title { get; private set; } = string.Empty;

    public VaultKey? Key { get; private set; }

    // Null for a team owner or admin who isn't in the vault.
    public TeamKeysModel? Keys { get; private set; }

    public bool HasLoaded { get; private set; }

    public CoreError? LoadFailure { get; private set; }

    public CoreError? KeysFailure => LoadFailure is null ? Keys?.LoadFailure : null;

    // A refused change reads the vault again, and the same refusal is said once.
    public CoreError? ShownLoadFailure => (LoadFailure ?? KeysFailure) is { } load
        && load.Code != Failure?.Error.Code && load.Code != Keys?.Failure?.Code ? load : null;

    // A flow is one action with its questions and dialogs, and the page runs one at a time.
    public bool InFlow { get; private set; }

    public VaultWork? Work { get; private set; }

    // Whose row the work is about.
    public string? WorkAccount { get; private set; }

    public VaultFailure? Failure { get; private set; }

    // Left, deleted or taken out: the page closes.
    public bool IsGone { get; private set; }

    public TeamRole? Role => Vault?.Role;

    public bool Manages => Role is TeamRole.Owner or TeamRole.Admin;

    // A role stays without a seat, and the vault is closed all the same.
    public bool HasSeat => Vault?.People.FirstOrDefault(member => member.Person.IsSelf)?.HasSeat != false;

    public bool IsPaused => _vaults.IsPaused(Team.Id);

    public bool TakesChanges => Manages && HasSeat && !IsPaused;

    public bool CanLeave => Role is not (null or TeamRole.Owner);

    public int Unsent => _unsent();

    public VaultPerson? Owner => Vault?.People.FirstOrDefault(member => member.Role == TeamRole.Owner)?.Person;

    public bool KnowsPeople => _vaults.KnowsPeople(Team.Id);

    // Everyone in the team who isn't in the vault.
    public IReadOnlyList<TeamPerson> Candidates
    {
        get
        {
            var inIt = (Vault?.People ?? []).Select(member => member.Person.Account).ToHashSet(StringComparer.Ordinal);
            return [.. _vaults.People(Team.Id).Where(person => !inIt.Contains(person.Person.Account))];
        }
    }

    // A first vault's roles are the ones people have in the team, which change on the web.
    public bool CanChangeRole(VaultMember member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return TakesChanges && Vault is { IsFirst: false } && member is { HasSeat: true, Person.IsSelf: false }
            && member.Role != TeamRole.Owner;
    }

    public bool CanRemove(VaultMember member)
    {
        ArgumentNullException.ThrowIfNull(member);
        return Manages && !member.Person.IsSelf && member.Role != TeamRole.Owner;
    }

    public bool CanRename(string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        var typed = name.Trim();
        return TakesChanges && Work is null && typed != Vault?.Name && VaultDraft.IsName(typed);
    }

    // What is in someone's way, null for nothing. While nobody has the key, only the note says so.
    public VaultLine? Status(VaultMember member, string team)
    {
        ArgumentNullException.ThrowIfNull(member);
        if (member.HasSeat && (Key is VaultKey.NoKey || Keys?.Status == TeamKeyStatus.NoKeys))
        {
            return null;
        }

        // The note says that their keys are on the way, so they have some.
        if (Key is VaultKey.Starting { Wait: VaultKeyWait.OwnerKeys waits } && waits.Owner.Account == member.Person.Account)
        {
            return null;
        }

        var status = Keys?.Member(member.Person.Account)?.Status;
        if (status == MemberKeyStatus.AwaitingConfirmation && !KnowsWaits(member))
        {
            status = null;
        }

        return VaultPeople.Status(member, status, team);
    }

    // Everyone reads as unconfirmed to a computer that can't open the vault itself.
    private bool KnowsWaits(VaultMember member) => member.Person.IsSelf
        ? Keys?.Status is TeamKeyStatus.AwaitingConfirmation or TeamKeyStatus.AwaitingAnotherAdmin
        : Keys?.Snapshot is { Holder: true };

    // An ended plan starts no key.
    public VaultKeyNote? Note => KeyNote is { Act: VaultKeyAct.CreateKey or VaultKeyAct.CreateTeamKeys } note && IsPaused
        ? note with { Act = null }
        : KeyNote;

    private VaultKeyNote? KeyNote
    {
        get
        {
            if (Vault is not { Role: { } role } vault || Keys is not { } keys || !HasSeat)
            {
                return null;
            }

            var reader = new VaultReader(role, Owner, Absence);
            switch (Key)
            {
                case null:
                    return vault.IsFirst ? VaultKeyNotes.Of(keys, reader, Team.Name ?? vault.Name) : null;
                case VaultKey.Stopped:
                    return VaultKeyNotes.Of(keys, reader, null) ?? VaultKeyNotes.Of(Key, reader);
                // Changes that wait are news to everyone in it, and come before what only holds up whoever is added.
                case VaultKey.Held when keys.Status
                    is TeamKeyStatus.RotationDue or TeamKeyStatus.UpdateNeeded or TeamKeyStatus.NewestWaits:
                    return VaultKeyNotes.Of(keys, reader, null);
                default:
                    return VaultKeyNotes.Of(Key, reader) ?? VaultKeyNotes.OfOwner(keys, Owner);
            }
        }
    }

    // The vault's key hangs on this person's new keys, so they are compared, never only accepted.
    public bool MustCompare(string account) => Key switch
    {
        VaultKey.KeysChanged changed => changed.Person.Account == account,
        VaultKey.Starting { Wait: VaultKeyWait.OwnerKeysChanged changed } => changed.Owner.Account == account,
        _ => Keys?.MustCompare(account) == true,
    };

    // The member a key dialog compares, null once they are out of the vault.
    public MemberKeys? Member(string account) => Keys?.Member(account)
        ?? (Vault?.People.FirstOrDefault(each => each.Person.Account == account) is { } member
            ? VaultPeople.Keys(member)
            : null);

    // A key can wait for the words of someone who was taken out since. Null for whoever is still in the vault.
    public VaultAbsence? Absence(VaultPerson person)
    {
        ArgumentNullException.ThrowIfNull(person);
        if (person.IsSelf || Vault?.People.Any(each => each.Person.Account == person.Account) != false)
        {
            return null;
        }

        return _vaults.People(Team.Id).FirstOrDefault(each => each.Person.Account == person.Account) switch
        {
            null when KnowsPeople => VaultAbsence.Team,
            // The owner opens every vault, listed or not.
            { Role: TeamRole.Owner } => null,
            _ => VaultAbsence.Vault,
        };
    }

    public async Task<VaultComparison> AskToCompareAsync(VaultKeyAct.CompareWords act)
    {
        ArgumentNullException.ThrowIfNull(act);
        var person = act.Person;
        if (Absence(person) is not { } absence)
        {
            var member = Member(person.Account)
                ?? VaultPeople.Keys(person, TeamRole.Member, MemberKeyStatus.AwaitingConfirmation);
            return new VaultComparison(
                member,
                member.Status == MemberKeyStatus.Alert
                    || (act.KeysChanged && member.Status != MemberKeyStatus.WordsDiffer),
                null);
        }

        // No list has their status any more, and only the core knows whether other keys are on offer.
        var newKeys = act.KeysChanged || await OffersKeysAsync(person).ConfigureAwait(true);
        return new VaultComparison(
            VaultPeople.Keys(
                person,
                TeamRole.Member,
                newKeys ? MemberKeyStatus.Alert : MemberKeyStatus.WordsDiffer),
            newKeys,
            VaultPeople.Gone(person, absence));
    }

    private async Task<bool> OffersKeysAsync(VaultPerson person)
    {
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            return await calls.GetKeyChangeAsync(person.Account, new ShownAs(person.Name, person.Email)).ConfigureAwait(true) is not null;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The dialog meets the same error and says it.
            return false;
        }
    }

    // Sync news. A flow asks about what the page showed, so news that comes during one is read as it ends.
    public Task FollowChangeAsync()
    {
        _changedInFlow |= InFlow;
        return InFlow ? Task.CompletedTask : LoadAsync();
    }

    public async Task RunFlowAsync(Func<Task> flow)
    {
        ArgumentNullException.ThrowIfNull(flow);
        if (InFlow)
        {
            return;
        }

        InFlow = true;
        Raise();
        try
        {
            await flow().ConfigureAwait(true);
            if (_changedInFlow)
            {
                await LoadAsync().ConfigureAwait(true);
            }
        }
        finally
        {
            InFlow = false;
            Raise();
        }
    }

    public async Task LoadAsync()
    {
        _changedInFlow = false;
        if (IsGone)
        {
            return;
        }

        var generation = ++_generation;
        try
        {
            var list = await _vaults.LoadAsync(Team.Id).ConfigureAwait(true);
            if (generation != _generation)
            {
                return;
            }

            LoadFailure = null;
            Show(list?.Vaults.FirstOrDefault(vault => vault.Id == VaultId));
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation != _generation)
            {
                return;
            }

            LoadFailure = error;
        }

        HasLoaded = true;
        if (Keys is null || IsGone)
        {
            Raise();
            return;
        }

        try
        {
            var key = await (await _calls().ConfigureAwait(true)).GetVaultKeyAsync(VaultId).ConfigureAwait(true);
            if (generation != _generation)
            {
                return;
            }

            Key = key;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation != _generation)
            {
                return;
            }

            LoadFailure ??= error;
        }

        // Its own change shows the rest.
        await Keys.LoadAsync().ConfigureAwait(true);
    }

    private void Show(TeamVault? found)
    {
        if (found is null)
        {
            // It was here before, so someone deleted it or took this person out.
            IsGone = Vault is not null;
            return;
        }

        var title = _vaults.Titles(Team.Id).GetValueOrDefault(found.Id) ?? found.Name;
        var isNew = Vault is null || Vault.Role != found.Role || Title != title;
        Vault = found;
        Title = title;
        if (!isNew)
        {
            return;
        }

        if (Keys is { } old)
        {
            old.Changed -= OnKeysChanged;
        }

        Keys = found.Role is { } role ? _makeKeys(new KeysTeam(found.Id, title, role, InVault: true)) : null;
        if (Keys is { } keys)
        {
            keys.Changed += OnKeysChanged;
        }
        else
        {
            Key = null;
        }
    }

    private void OnKeysChanged(object? sender, EventArgs e) => Raise();

    private void Raise() => Changed?.Invoke(this, EventArgs.Empty);

    public Task<bool> RenameAsync(string name)
    {
        ArgumentNullException.ThrowIfNull(name);
        return CanRename(name)
            ? PerformAsync(VaultWork.Renaming, null, calls => calls.RenameVaultAsync(VaultId, name.Trim()))
            : Task.FromResult(false);
    }

    public Task<bool> SetRoleAsync(VaultMember member, TeamRole role)
    {
        ArgumentNullException.ThrowIfNull(member);
        return CanChangeRole(member) && member.Role != role
            ? PerformAsync(VaultWork.ChangingRole, member.Person, calls => calls.PutVaultPersonAsync(VaultId, member.Person, role))
            : Task.FromResult(false);
    }

    // True once everyone is in it. Whoever the server refused stays in the draft, with why.
    public async Task<bool> AddAsync(VaultDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        var everyone = await draft.PutPeopleAsync(VaultId, _calls).ConfigureAwait(true);
        await LoadAsync().ConfigureAwait(true);
        draft.ReadTeamRoles(Candidates);
        return everyone;
    }

    // What may be lost, read before the question so the question is true. Null when it couldn't be read: no question then.
    public async Task<VaultRemoval?> AskToRemoveAsync(VaultMember member)
    {
        ArgumentNullException.ThrowIfNull(member);
        if (!CanRemove(member))
        {
            return null;
        }

        var (read, risk) = await ReadAsync(
            VaultWork.Removing,
            member.Person,
            calls => calls.GetVaultRemovalRiskAsync(VaultId, member.Person.Account)).ConfigureAwait(true);
        return read ? new VaultRemoval(member, risk) : null;
    }

    // True when the danger came up after the question: the person reads the warning first, so it is asked again.
    public async Task<bool> RemoveAsync(VaultRemoval removal)
    {
        ArgumentNullException.ThrowIfNull(removal);
        var atRisk = false;
        await PerformAsync(VaultWork.Removing, removal.Member.Person, async calls =>
            atRisk = await RefusedAtRiskAsync(calls, removal.Member.Person.Account, removal.Risk is not null).ConfigureAwait(true))
            .ConfigureAwait(true);
        return atRisk;
    }

    public async Task<VaultLeaving?> AskToLeaveAsync()
    {
        if (!CanLeave)
        {
            return null;
        }

        var (read, only) = await ReadAsync(
            VaultWork.Leaving,
            null,
            calls => calls.OnlyThisAccountHasVaultKeyAsync(VaultId)).ConfigureAwait(true);
        return read ? new VaultLeaving(Unsent, only) : null;
    }

    // As RemoveAsync: true when the question has to be asked again.
    public async Task<bool> LeaveAsync(VaultLeaving leaving)
    {
        ArgumentNullException.ThrowIfNull(leaving);
        if (Vault?.People.FirstOrDefault(member => member.Person.IsSelf)?.Person.Account is not { } account)
        {
            return false;
        }

        var atRisk = false;
        await EndAsync(VaultWork.Leaving, async calls =>
        {
            atRisk = await RefusedAtRiskAsync(calls, account, leaving.OnlyHolder).ConfigureAwait(true);
            return !atRisk;
        }).ConfigureAwait(true);
        return atRisk;
    }

    public Task DeleteAsync() => EndAsync(VaultWork.Deleting, async calls =>
    {
        await calls.DeleteVaultAsync(VaultId).ConfigureAwait(true);
        return true;
    });

    public Task<bool> CreateKeyAsync() => CreateKeyAsync(Owner);

    private Task<bool> CreateKeyAsync(VaultPerson? owner) =>
        PerformAsync(VaultWork.CreatingKey, null, calls => calls.RequestVaultKeyAsync(VaultId, owner));

    // The note's button. compare shows the words and answers whether they matched. Only the note says who owns the vault
    // (core ADR 0160), so words compared from a person's row ask for no key.
    public async Task CompareAsync(VaultKeyAct.CompareWords act, Func<VaultComparison, Task<bool>> compare)
    {
        ArgumentNullException.ThrowIfNull(act);
        ArgumentNullException.ThrowIfNull(compare);
        // The list may name another owner by the time the words are compared.
        var asked = OwnerAsked?.Account == act.Person.Account;
        var comparison = await AskToCompareAsync(act).ConfigureAwait(true);
        // Someone on neither list is told that comparing gives them no key. An ended plan makes none.
        if (await compare(comparison).ConfigureAwait(true) && asked && comparison.Gone is null && !IsPaused)
        {
            // Under the name the words were compared for, which is the one the core kept.
            await CreateKeyAsync(VaultPeople.Of(comparison.Person)).ConfigureAwait(true);
        }
        else
        {
            await LoadAsync().ConfigureAwait(true);
        }
    }

    private VaultPerson? OwnerAsked => Key is VaultKey.Starting { Wait: var wait }
        ? wait switch
        {
            VaultKeyWait.CompareOwner compare => compare.Owner,
            VaultKeyWait.OwnerKeysChanged changed => changed.Owner,
            VaultKeyWait.OwnerWordsDiffer differ => differ.Owner,
            _ => null,
        }
        : null;

    private async Task<bool> RefusedAtRiskAsync(ITeamCalls calls, string account, bool knowing)
    {
        try
        {
            await calls.RemoveVaultPersonAsync(VaultId, account, knowing).ConfigureAwait(true);
            return false;
        }
        catch (TableProException exception) when (exception.Code == KeyAtRisk)
        {
            return true;
        }
    }

    private async Task<(bool Read, T? Value)> ReadAsync<T>(VaultWork work, VaultPerson? person, Func<ITeamCalls, Task<T>> read)
    {
        T? value = default;
        var done = await RunAsync(work, person, async calls => value = await read(calls).ConfigureAwait(true)).ConfigureAwait(true);
        Raise();
        return (done, value);
    }

    private async Task<bool> PerformAsync(VaultWork work, VaultPerson? person, Func<ITeamCalls, Task> call)
    {
        var done = await RunAsync(work, person, call).ConfigureAwait(true);
        await LoadAsync().ConfigureAwait(true);
        Raise();
        return done;
    }

    // What was never sent stays in the core until the person discards it (core ADR 0051).
    private async Task EndAsync(VaultWork work, Func<ITeamCalls, Task<bool>> call)
    {
        var ended = false;
        await RunAsync(work, null, async calls => ended = await call(calls).ConfigureAwait(true)).ConfigureAwait(true);
        IsGone = IsGone || ended;
        try
        {
            await (ended ? _vaults.LoadAsync(Team.Id) : LoadAsync()).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The vault is gone either way, and the next sync event reads the list again.
        }

        Raise();
    }

    private async Task<bool> RunAsync(VaultWork work, VaultPerson? person, Func<ITeamCalls, Task> call)
    {
        if (Work is not null)
        {
            return false;
        }

        Work = work;
        WorkAccount = person?.Account;
        Failure = null;
        Raise();
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            await _stepUp.RunAsync(() => call(calls)).ConfigureAwait(true);
            return true;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            // A sign-in page the person closed says nothing.
            if (error.Code != KeyErrors.Cancelled.Code)
            {
                Failure = new VaultFailure(work, person, error);
            }

            return false;
        }
        finally
        {
            Work = null;
            WorkAccount = null;
        }
    }
}
