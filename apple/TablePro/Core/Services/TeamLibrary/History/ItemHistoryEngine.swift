//
//  ItemHistoryEngine.swift
//  TablePro
//

import Foundation
import TableProFFI

// The earlier versions of a vault's items (core ADR 0161). Only the access and the deleted items answer offline.
nonisolated protocol ItemHistoryEngine: Sendable {
    func itemHistoryAccess(vault: String) async throws -> ItemHistoryAccessTag
    func itemVersions(vault: String, item: TeamLibraryItemRef) async throws -> ItemHistoryInfo
    func restoreItemVersion(vault: String, item: TeamLibraryItemRef, digest: String) async throws -> TeamPublishInfo
    func clearItemHistory(vault: String, item: TeamLibraryItemRef) async throws
    func clearVaultHistory(vault: String) async throws
    func deletedVaultItems(vault: String) async throws -> [DeletedVaultItemInfo]
}

// What this account may do with a vault's versions, once a server answered.
internal struct ItemHistoryAccess: Equatable, Sendable {
    let canRestore: Bool
    let canClear: Bool
    let canClearVault: Bool

    init(canRestore: Bool, canClear: Bool, canClearVault: Bool) {
        self.canRestore = canRestore
        self.canClear = canClear
        self.canClearVault = canClearVault
    }

    init?(_ tag: ItemHistoryAccessTag?) {
        guard case .available(let canRestore, let canClear, let canClearVault)? = tag else { return nil }
        self.init(canRestore: canRestore, canClear: canClear, canClearVault: canClearVault)
    }
}
