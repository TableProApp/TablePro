using TablePro.Interop;

namespace TablePro.App.Model;

// Local is this computer's copy, null when it has none: one never taken, or an item that is deleted.
public sealed record ItemHistoryRead(ItemHistory History, TeamItem? Local);

public sealed partial class TeamLibraryModel
{
    private Dictionary<string, ItemHistoryAccess> _histories = new(StringComparer.Ordinal);

    // Null while there is nothing of it to show: until a server said so, a place for it would come and go.
    public ItemHistoryAccess.Available? HistoryOf(string team) =>
        _histories.GetValueOrDefault(team) as ItemHistoryAccess.Available;

    // An ended plan takes no restore, which is an edit.
    public bool CanRestore(string team) =>
        HistoryOf(team) is { CanRestore: true } && Team(team) is { TakesChanges: true };

    private static async Task<Dictionary<string, ItemHistoryAccess>> HistoriesAsync(
        ITeamCalls calls,
        IReadOnlyList<TeamLibraryTeam> teams)
    {
        var read = new Dictionary<string, ItemHistoryAccess>(StringComparer.Ordinal);
        foreach (var team in teams)
        {
            try
            {
                read[team.TeamId] = await calls.GetItemHistoryAccessAsync(team.TeamId).ConfigureAwait(true);
            }
            catch (TableProException)
            {
                // The library shows without it.
            }
        }

        return read;
    }

    public Task<(ItemHistoryRead? Read, CoreError? Failure)> ReadHistoryAsync(
        TeamDestination vault,
        TeamItemRef item) => AskAsync(vault, async (calls, owner) =>
        {
            var history = await calls.GetItemVersionsAsync(vault.TeamId, item).ConfigureAwait(true);
            var teams = await calls.GetTeamLibraryAsync(owner).ConfigureAwait(true);
            var local = teams.FirstOrDefault(team => team.TeamId == vault.TeamId)?.Items.FirstOrDefault(each =>
                each.Kind == item.Kind && string.Equals(each.Id, item.Id, StringComparison.OrdinalIgnoreCase));
            return new ItemHistoryRead(history, local);
        });

    public Task<(IReadOnlyList<DeletedVaultItem>? Items, CoreError? Failure)> ReadDeletedItemsAsync(TeamDestination vault) =>
        AskAsync(vault, (calls, _) => calls.GetDeletedVaultItemsAsync(vault.TeamId));

    // Refused is the core's own error, whose code says what to do next; Outcome words the rest as any edit's.
    public async Task<(TeamPublishOutcome Outcome, CoreError? Refused)> RestoreVersionAsync(
        TeamDestination vault,
        TeamItemRef item,
        string digest)
    {
        ArgumentNullException.ThrowIfNull(vault);
        CoreError? refused = null;
        var outcome = await PublishAsync(vault, async (calls, _) =>
        {
            try
            {
                return await calls.RestoreItemVersionAsync(vault.TeamId, item, digest).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                refused = exception.Error;
                throw;
            }
        }).ConfigureAwait(true);
        return (outcome, refused);
    }

    // Item null clears the whole vault's.
    public async Task<CoreError?> ClearHistoryAsync(TeamDestination vault, TeamItemRef? item)
    {
        ArgumentNullException.ThrowIfNull(vault);
        var (_, failure) = await AskAsync(vault, async (calls, _) =>
        {
            Task Clear() => item is null
                ? calls.ClearVaultHistoryAsync(vault.TeamId)
                : calls.ClearItemHistoryAsync(vault.TeamId, item);
            await (_stepUp is { } stepUp ? stepUp.RunAsync(Clear) : Clear()).ConfigureAwait(true);
            return true;
        }).ConfigureAwait(true);
        return failure;
    }

    // Under the sign-in the person opened it with, and no other.
    private async Task<(T? Answer, CoreError? Failure)> AskAsync<T>(
        TeamDestination vault,
        Func<ITeamCalls, TeamLibraryOwner, Task<T>> ask)
    {
        ArgumentNullException.ThrowIfNull(vault);
        if (vault.Session is null || vault.Session != _session() || vault.Owner is not { } owner)
        {
            return (default, KeyErrors.Changed);
        }

        try
        {
            var answer = await ask(await _calls().ConfigureAwait(true), owner).ConfigureAwait(true);
            return vault.Session == _session() ? (answer, null) : (default, KeyErrors.Changed);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return (default, error);
        }
    }
}
