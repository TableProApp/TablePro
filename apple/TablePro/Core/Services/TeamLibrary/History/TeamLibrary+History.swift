//
//  TeamLibrary+History.swift
//  TablePro
//

import Foundation
import TableProFFI

extension TeamLibrary {
    // Nil where there is nothing of it to show. A restore is an edit, which an ended plan doesn't take.
    func historyAccess(of vaultID: String) -> ItemHistoryAccess? {
        guard let access = ItemHistoryAccess(history[vaultID]) else { return nil }
        return ItemHistoryAccess(
            canRestore: access.canRestore && editableTeamIDs.contains(vaultID),
            canClear: access.canClear,
            canClearVault: access.canClearVault
        )
    }

    var historyVaultIDs: Set<String> {
        Set(history.keys.filter { historyAccess(of: $0) != nil })
    }

    // False once every vault's server said it keeps none. Until one answered, a command for it only dims.
    var mayHaveHistory: Bool {
        history.values.contains { $0 != .unavailable }
    }

    func versions(of item: TeamLibraryItemRef, in vault: TeamLibraryDestination) async throws -> ItemHistoryInfo {
        try await readHistory(in: vault) { try await $0.itemVersions(vault: vault.teamID, item: item) }
    }

    func deletedItems(in vault: TeamLibraryDestination) async throws -> [DeletedVaultItemInfo] {
        try await readHistory(in: vault) { try await $0.deletedVaultItems(vault: vault.teamID) }
    }

    func restore(
        _ item: TeamLibraryItemRef,
        digest: String,
        in vault: TeamLibraryDestination
    ) async throws -> TeamLibraryPublishResult {
        let isVault = writableTeams.first { $0.id == vault.teamID }?.isVault == true
        let publish = try await onEngine(for: vault) { engine, _ in
            try await engine.restoreItemVersion(vault: vault.teamID, item: item, digest: digest)
        }
        return try Self.result(of: publish, inVault: isVault)
    }

    // Of the whole vault without an item.
    func clearHistory(of item: TeamLibraryItemRef?, in vault: TeamLibraryDestination) async throws {
        try await confirmingAccount { [self] in
            try await readHistory(in: vault) { engine in
                if let item {
                    try await engine.clearItemHistory(vault: vault.teamID, item: item)
                } else {
                    try await engine.clearVaultHistory(vault: vault.teamID)
                }
            }
        }
    }
}
