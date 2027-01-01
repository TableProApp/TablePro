using TablePro.Interop;

namespace TablePro.App.Model.Tests;

internal sealed partial class FakeTeamCalls
{
    // No entry: the core can't say yet.
    public Dictionary<string, ItemHistoryAccess> HistoryAccess { get; } = new(StringComparer.Ordinal);

    public ItemHistory History { get; set; } = new(null, false, []);

    public IReadOnlyList<DeletedVaultItem> Deleted { get; set; } = [];

    public TeamPublish Restored { get; set; } = new(1, 0, 0, null);

    public Task<ItemHistoryAccess> GetItemHistoryAccessAsync(string vault) =>
        Answer($"history-access {vault}", HistoryAccess.GetValueOrDefault(vault) ?? new ItemHistoryAccess.Unknown());

    public Task<ItemHistory> GetItemVersionsAsync(string vault, TeamItemRef item) =>
        Answer($"versions {vault} {item.Kind} {item.Id}", History);

    public Task<TeamPublish> RestoreItemVersionAsync(string vault, TeamItemRef item, string digest, string? currentDigest) =>
        Answer($"restore {vault} {item.Kind} {item.Id} {digest} over {currentDigest ?? "nothing"}", Restored);

    public Task ClearItemHistoryAsync(string vault, TeamItemRef item) =>
        Answer($"clear-history {vault} {item.Kind} {item.Id}", true);

    public Task ClearVaultHistoryAsync(string vault) => Answer($"clear-history {vault}", true);

    public Task<IReadOnlyList<DeletedVaultItem>> GetDeletedVaultItemsAsync(string vault) =>
        Answer($"deleted {vault}", Deleted);
}
