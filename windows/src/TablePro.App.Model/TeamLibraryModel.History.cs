using TablePro.Interop;

namespace TablePro.App.Model;

// Local is this computer's copy, null when it has none: one never taken, or an item that is deleted. MayBeOld: the sync
// before the read failed, so the vault's copy in it may be an earlier one.
public sealed record ItemHistoryRead(ItemHistory History, TeamItem? Local, bool MayBeOld = false);

public sealed partial class TeamLibraryModel
{
    private Dictionary<string, ItemHistoryAccess> _histories = new(StringComparer.Ordinal);

    // Null while there is nothing of it to show: until a server said so, a place for it would come and go.
    public ItemHistoryAccess.Available? HistoryOf(string team) =>
        _histories.GetValueOrDefault(team) as ItemHistoryAccess.Available;

    // An ended plan takes no restore, which is an edit.
    public bool CanRestore(string team) =>
        HistoryOf(team) is { CanRestore: true } && Team(team) is { TakesChanges: true };

    // The server keeps the copy a deletion replaces, with no end date, but only a sealed one (core ADR 0161). What it
    // hasn't taken of an item is nowhere else.
    public bool CanRestoreDeleted(IEnumerable<(string Team, TeamItemRef Item)> items) => LoadFailure is null && items.All(each =>
        CanRestore(each.Team)
        && Team(each.Team) is { Encryption.State: TeamEncryptionState.Sealed, WaitingItems: 0 }
        && !Unsent.Any(edit => edit.TeamId == each.Team && edit.Item.Kind == each.Item.Kind
            && string.Equals(edit.Item.Id, each.Item.Id, StringComparison.OrdinalIgnoreCase)));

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

    // After a pass: the versions come from the server and the copy beside them from this computer, which the next poll
    // alone would bring up to date. A pass also fails over what this vault has no part in, so the versions show
    // all the same.
    public Task<(ItemHistoryRead? Read, CoreError? Failure)> ReadHistoryAsync(
        TeamDestination vault,
        TeamItemRef item) => AskAsync(vault, async (calls, owner) =>
        {
            var failed = false;
            try
            {
                await calls.SyncNowAsync().ConfigureAwait(true);
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is not null)
            {
                failed = true;
            }

            if (vault.Session != _session())
            {
                throw new TableProException(KeyErrors.Changed);
            }

            var history = await calls.GetItemVersionsAsync(vault.TeamId, item).ConfigureAwait(true);
            var teams = await calls.GetTeamLibraryAsync(owner).ConfigureAwait(true);
            var local = teams.FirstOrDefault(team => team.TeamId == vault.TeamId)?.Items.FirstOrDefault(each =>
                each.Kind == item.Kind && string.Equals(each.Id, item.Id, StringComparison.OrdinalIgnoreCase));
            return new ItemHistoryRead(history, local, failed);
        });

    public Task<(IReadOnlyList<DeletedVaultItem>? Items, CoreError? Failure)> ReadDeletedItemsAsync(TeamDestination vault) =>
        AskAsync(vault, (calls, _) => calls.GetDeletedVaultItemsAsync(vault.TeamId));

    // Refused is the core's own error, whose code says what to do next; Outcome words the rest as any edit's. Shown is
    // what the person answered about: once the vault's copy is another, nothing is restored and they look again.
    public async Task<(TeamPublishOutcome Outcome, CoreError? Refused)> RestoreVersionAsync(
        TeamDestination vault,
        TeamItemRef item,
        ItemHistoryRead shown,
        string digest)
    {
        ArgumentNullException.ThrowIfNull(vault);
        ArgumentNullException.ThrowIfNull(shown);
        var (now, refused) = await ReadHistoryAsync(vault, item).ConfigureAwait(true);
        if (refused is null)
        {
            await RefreshAsync().ConfigureAwait(true);
            refused = now is null || ItemVersions.Moved(shown, now, digest)
                ? Refusal("sync.changed")
                : RestoreRefusal(vault.TeamId);
        }

        if (vault.Session != _session())
        {
            return (TeamPublishOutcome.SignedOut.Instance, null);
        }

        if (refused is not null)
        {
            return (new TeamPublishOutcome.Failed(refused.Code), refused);
        }

        var outcome = await PublishAsync(vault, async (calls, _) =>
        {
            try
            {
                return await calls.RestoreItemVersionAsync(vault.TeamId, item, digest, shown.History.CurrentDigest)
                    .ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                refused = exception.Error;
                throw;
            }
        }).ConfigureAwait(true);
        return (outcome, refused);
    }

    // The plan, the role or the vault can end while the person reads the question.
    private CoreError? RestoreRefusal(string team) => (Team(team), HistoryOf(team)) switch
    {
        (null, _) or (_, null) => Refusal("sync.not_found"),
        ({ Paused: true }, _) => Refusal("sync.license_expired"),
        _ => CanRestore(team) ? null : Refusal("sync.vault_role_required"),
    };

    private static CoreError Refusal(string code) => new(code, [code], "the restore was not sent", null, null);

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
