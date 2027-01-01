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

    // Whether an item this account deletes now can come back as it is here. The server keeps only sealed copies (core ADR
    // 0161), and it has none of an unsent change.
    func restoresDeleted(_ item: TeamLibraryItemRef, in vaultID: String) -> Bool {
        guard historyAccess(of: vaultID)?.canRestore == true, unsentFailure == nil,
              let status = encryption[vaultID], status.state == .sealed, !status.hasItemsInTheClear
        else { return false }
        let key = QueryItemKey(item)
        return !unsent.contains { $0.teamId == vaultID && QueryItemKey($0.item) == key }
    }

    var historyVaultIDs: Set<String> {
        Set(history.keys.filter { historyAccess(of: $0) != nil })
    }

    // False once every vault's server said it keeps none. Until one answered, a command for it only dims.
    var mayHaveHistory: Bool {
        history.values.contains { $0 != .unavailable }
    }

    // Why an edit of the vault's items can't go out now, nil when it can.
    func restoreRefusal(in vaultID: String) -> TeamLibraryFailure? {
        guard ItemHistoryAccess(history[vaultID])?.canRestore == true else { return .writeForbidden }
        return editableTeamIDs.contains(vaultID) ? nil : .licenseExpired
    }

    // After a pass: the versions come from the server and the vault's copy from this Mac, which only the next poll would
    // bring up to date. A pass also fails over what this vault has no part in, so the versions show all the same.
    func versions(of item: TeamLibraryItemRef, in vault: TeamLibraryDestination) async throws -> ItemHistoryRead {
        let synced = try await readHistory(in: vault) { engine, _ in
            do {
                try await engine.syncNow(why: .person)
                return true
            } catch {
                return false
            }
        }
        return try await readHistory(in: vault) { engine, owner in
            let info = try await engine.itemVersions(vault: vault.teamID, item: item)
            let teams = (try? await engine.teamLibrary(expectedOwner: owner)) ?? []
            let local = teams.first { $0.teamId == vault.teamID }?.items.first {
                $0.kind == item.kind && $0.id.caseInsensitiveCompare(item.id) == .orderedSame
            }
            return ItemHistoryRead(info: info, local: local, mayBeOld: !synced)
        }
    }

    func deletedItems(in vault: TeamLibraryDestination) async throws -> [DeletedVaultItemInfo] {
        try await readHistory(in: vault) { engine, _ in try await engine.deletedVaultItems(vault: vault.teamID) }
    }

    // `currentDigest` is of the vault's copy the person saw, nil for a deleted item. The core replaces no other copy.
    func restore(
        _ item: TeamLibraryItemRef,
        digest: String,
        currentDigest: String?,
        in vault: TeamLibraryDestination
    ) async throws -> TeamLibraryPublishResult {
        let isVault = writableTeams.first { $0.id == vault.teamID }?.isVault == true
        let publish = try await onEngine(for: vault) { engine, _ in
            try await engine.restoreItemVersion(
                vault: vault.teamID, item: item, digest: digest, currentDigest: currentDigest
            )
        }
        return try Self.result(of: publish, inVault: isVault)
    }

    // Of the whole vault without an item.
    func clearHistory(of item: TeamLibraryItemRef?, in vault: TeamLibraryDestination) async throws {
        try await confirmingAccount { [self] in
            try await readHistory(in: vault) { engine, _ in
                if let item {
                    try await engine.clearItemHistory(vault: vault.teamID, item: item)
                } else {
                    try await engine.clearVaultHistory(vault: vault.teamID)
                }
            }
        }
    }
}
