using TablePro.Interop;

namespace TablePro.App.Model;

// New vault: the vault first, then its people. Once it is made, only the people left over are sent again.
public sealed class NewVaultModel
{
    // The server answers these only where no earlier call with the same name made a vault either.
    private static readonly HashSet<string> NoneMade = new(StringComparer.Ordinal)
    {
        "sync.not_found",
        "sync.validation_failed",
        "sync.too_many_vaults",
    };

    // This call made none, and an earlier one may have. Any other failure can hide a vault.
    private static readonly HashSet<string> Refusals = new(StringComparer.Ordinal)
    {
        "sync.seat_required",
        "sync.feature_required",
        "sync.license_expired",
        "sync.device_removed",
        "sync.device_not_approved",
        "sync.interactive_sign_in_required",
        "sync.step_up_required",
        "sync.rate_limited",
        "sync.server_too_old",
        "sync.signed_out",
    };

    private readonly TeamVaultsModel _vaults;
    private readonly Func<Task<ITeamCalls>> _calls;
    private string _name = string.Empty;

    public NewVaultModel(VaultTeam? team, TeamVaultsModel vaults, Func<Task<ITeamCalls>> calls)
    {
        ArgumentNullException.ThrowIfNull(vaults);
        ArgumentNullException.ThrowIfNull(calls);
        _vaults = vaults;
        _calls = calls;
        Teams = vaults.TeamsToMakeIn;
        Team = Teams.FirstOrDefault(each => each.Id == team?.Id) ?? (Teams.Count > 0 ? Teams[0] : null);
    }

    public IReadOnlyList<VaultTeam> Teams { get; }

    public VaultTeam? Team { get; private set; }

    public VaultDraft Draft { get; } = new();

    public string Name
    {
        get => _name;
        set
        {
            if (CanChange)
            {
                _name = value;
            }
        }
    }

    // The vault's id once the server has it.
    public string? Made { get; private set; }

    // Why there is no vault yet. A person the server refused has a reason of their own in the draft.
    public CoreError? Failure { get; private set; }

    // The answer to Create was lost. Only the same name in the same team leads to the vault it may have made.
    public bool MayExist { get; private set; }

    public bool CanChange => Made is null && !MayExist;

    // The owner gets into every vault, so none is made before the person sees who that is.
    public bool CanCreate => Made is not null || (KnowsOwner && VaultDraft.IsName(Name));

    public bool KnowsPeople => Team is not null && _vaults.KnowsPeople(Team.Id);

    public IReadOnlyList<TeamPerson> Candidates => Team is null ? [] : _vaults.People(Team.Id);

    public VaultPerson? Owner => Candidates.FirstOrDefault(person => person.Role == TeamRole.Owner)?.Person;

    // The core starts no key for an owner nobody here can name.
    public bool KnowsOwner => Owner is { } owner && (owner.IsSelf || VaultPeople.NameOf(owner) is not null);

    // The list was read and names no owner, so only reading it again can help. An unread list has its own way to do that.
    public bool MissesOwner => Made is null && KnowsPeople && !KnowsOwner;

    // The people picked are the other team's.
    public void Pick(VaultTeam team)
    {
        ArgumentNullException.ThrowIfNull(team);
        if (CanChange && team.Id != Team?.Id)
        {
            Team = team;
            Draft.Clear();
        }
    }

    public async Task ReadPeopleAsync()
    {
        if (Team is not { } team)
        {
            return;
        }

        try
        {
            Failure = null;
            await _vaults.LoadAsync(team.Id).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            Failure = error;
        }
    }

    // True once the vault is there with everyone in it.
    public async Task<bool> CreateAsync()
    {
        if (!CanCreate || Team is not { } team)
        {
            return false;
        }

        Failure = null;
        if (Made is null && !await MakeAsync(team.Id).ConfigureAwait(true))
        {
            return false;
        }

        var everyone = await Draft.PutPeopleAsync(Made!, _calls).ConfigureAwait(true);
        try
        {
            await _vaults.LoadAsync(team.Id).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The vault's page reads the list again, and says why it can't.
        }

        return everyone;
    }

    private async Task<bool> MakeAsync(string team)
    {
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            try
            {
                Made = await calls.MakeVaultAsync(team, Name.Trim(), Owner).ConfigureAwait(true);
                MayExist = false;
                return true;
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
            {
                MayExist = !NoneMade.Contains(error.Code) && (MayExist || !Refusals.Contains(error.Code));
                Failure = error;
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            Failure = error;
        }

        return false;
    }
}
