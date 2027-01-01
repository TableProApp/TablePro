using TablePro.Interop;

namespace TablePro.App.Model;

// The core's calls for a vault item's earlier versions (core ADR 0161).
public interface IItemHistoryCalls
{
    Task<ItemHistoryAccess> GetItemHistoryAccessAsync(string vault);

    Task<ItemHistory> GetItemVersionsAsync(string vault, TeamItemRef item);

    Task<TeamPublish> RestoreItemVersionAsync(string vault, TeamItemRef item, string digest, string? currentDigest);

    Task ClearItemHistoryAsync(string vault, TeamItemRef item);

    Task ClearVaultHistoryAsync(string vault);

    Task<IReadOnlyList<DeletedVaultItem>> GetDeletedVaultItemsAsync(string vault);
}
