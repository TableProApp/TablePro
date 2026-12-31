using TablePro.Interop;

namespace TablePro.App.Model;

// New vault: the vault first, then its people. Once it is made, only the people left over are sent again.
public sealed class NewVaultModel
{
    private readonly TeamVaultsModel _vaults;
    private readonly Func<Task<ITeamCalls>> _calls;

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

    public string Name { get; set; } = string.Empty;

    // The vault's id once the server has it.
    public string? Made { get; private set; }

    // Why there is no vault yet. A person the server refused has a reason of their own in the draft.
    public CoreError? Failure { get; private set; }

    public bool CanCreate => Made is not null || (Team is not null && VaultDraft.IsName(Name));

    public bool KnowsPeople => Team is not null && _vaults.KnowsPeople(Team.Id);

    public IReadOnlyList<TeamPerson> Candidates => Team is null ? [] : _vaults.People(Team.Id);

    public VaultPerson? Owner => Candidates.FirstOrDefault(person => person.Role == TeamRole.Owner)?.Person;

    // The people picked are the other team's.
    public void Pick(VaultTeam team)
    {
        ArgumentNullException.ThrowIfNull(team);
        if (Made is null && team.Id != Team?.Id)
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
        try
        {
            Made ??= await (await _calls().ConfigureAwait(true)).MakeVaultAsync(team.Id, Name.Trim()).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            Failure = error;
            return false;
        }

        var everyone = await Draft.PutPeopleAsync(Made, _calls).ConfigureAwait(true);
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
}
