using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// What a vault's version history allows this account (core ADR 0161).
public abstract record ItemHistoryAccess
{
    private ItemHistoryAccess()
    {
    }

    // The server keeps no versions, or the vault isn't encrypted: nothing of it shows.
    public sealed record Unavailable : ItemHistoryAccess;

    // No server answered since the app started.
    public sealed record Unknown : ItemHistoryAccess;

    public sealed record Available(bool CanRestore, bool CanClear, bool CanClearVault) : ItemHistoryAccess;
}

public enum ItemVersionState
{
    Readable,

    // The item was deleted here and brought back since.
    Deleted,
    Unreadable,
}

// WrittenBy, DeviceName, ThisDevice and WrittenAt are the server's word: shown, and nothing is decided on them. WrittenBy
// is null once the account is deleted. Item and Digest are null unless it is readable. AsksPassword: the vault's password
// doesn't come back with this address.
public sealed record ItemVersion(
    DateTimeOffset WrittenAt,
    VaultPerson? WrittenBy,
    string? DeviceName,
    bool ThisDevice,
    ItemVersionState State,
    TeamItem? Item = null,
    string? Digest = null,
    bool AsksPassword = false);

// Current is the vault's copy, null once the item is deleted; the library has this computer's. CurrentDigest names that
// copy to a restore. Versions are newest first.
public sealed record ItemHistory(
    TeamItem? Current,
    bool UnsentEdit,
    IReadOnlyList<ItemVersion> Versions,
    string? CurrentDigest = null);

// Last is the item as this computer last had it, null when it never did.
public sealed record DeletedVaultItem(TeamItemRef Item, TeamItem? Last);

internal static partial class Mapping
{
    public static ItemHistoryAccess HistoryAccess(Native.ItemHistoryAccessTag access) => access switch
    {
        Native.ItemHistoryAccessTag.Available open =>
            new ItemHistoryAccess.Available(open.CanRestore, open.CanClear, open.CanClearVault),
        Native.ItemHistoryAccessTag.Unknown => new ItemHistoryAccess.Unknown(),
        _ => new ItemHistoryAccess.Unavailable(),
    };

    public static ItemHistory History(Native.ItemHistoryInfo history) => new(
        history.Current is { } current ? Item(current) : null,
        history.UnsentEdit,
        [.. history.Versions.Select(Version)],
        history.CurrentDigest);

    public static DeletedVaultItem Deleted(Native.DeletedVaultItemInfo deleted) =>
        new(Ref(deleted.Item), deleted.Last is { } last ? Item(last) : null);

    private static ItemVersion Version(Native.ItemVersionInfo version) => new(
        // A time no date holds is still the server's word, and the rest of the list has to show.
        DateTimeOffset.FromUnixTimeMilliseconds(Math.Clamp(
            version.WrittenAtMs,
            DateTimeOffset.MinValue.ToUnixTimeMilliseconds(),
            DateTimeOffset.MaxValue.ToUnixTimeMilliseconds())),
        version.WrittenBy is { } person ? Person(person) : null,
        version.DeviceName,
        version.ThisDevice,
        version.State switch
        {
            Native.ItemVersionStateTag.Readable => ItemVersionState.Readable,
            Native.ItemVersionStateTag.Deleted => ItemVersionState.Deleted,
            _ => ItemVersionState.Unreadable,
        },
        version.Item is { } item ? Item(item) : null,
        version.Digest,
        version.AsksPassword);
}

// sync.network without the server, except for the deleted items, which this computer knows.
public sealed partial class TableProSync
{
    public async Task<ItemHistoryAccess> GetItemHistoryAccessAsync(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        return Mapping.HistoryAccess(await CoreCall.RunAsync(() => _service.ItemHistoryAccess(vault)).ConfigureAwait(false));
    }

    public async Task<ItemHistory> GetItemVersionsAsync(string vault, TeamItemRef item)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentNullException.ThrowIfNull(item);
        var named = Mapping.ItemRef(item);
        return Mapping.History(await CoreCall.RunAsync(() => _service.ItemVersions(vault, named)).ConfigureAwait(false));
    }

    // Digest is the version's and currentDigest the vault's copy's, both as shown: sync.changed once either is another.
    // Edits 0: the vault already has it like this.
    public async Task<TeamPublish> RestoreItemVersionAsync(
        string vault,
        TeamItemRef item,
        string digest,
        string? currentDigest)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentNullException.ThrowIfNull(item);
        ArgumentException.ThrowIfNullOrEmpty(digest);
        var named = Mapping.ItemRef(item);
        return Mapping.Publish(
            await CoreCall.RunAsync(() => _service.RestoreItemVersion(vault, named, digest, currentDigest))
                .ConfigureAwait(false));
    }

    public Task ClearItemHistoryAsync(string vault, TeamItemRef item)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        ArgumentNullException.ThrowIfNull(item);
        var named = Mapping.ItemRef(item);
        return CoreCall.RunAsync(() => _service.ClearItemHistory(vault, named));
    }

    public Task ClearVaultHistoryAsync(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        return CoreCall.RunAsync(() => _service.ClearVaultHistory(vault));
    }

    public async Task<IReadOnlyList<DeletedVaultItem>> GetDeletedVaultItemsAsync(string vault)
    {
        ArgumentException.ThrowIfNullOrEmpty(vault);
        var deleted = await CoreCall.RunAsync(() => _service.DeletedVaultItems(vault)).ConfigureAwait(false);
        return [.. deleted.Select(Mapping.Deleted)];
    }
}
