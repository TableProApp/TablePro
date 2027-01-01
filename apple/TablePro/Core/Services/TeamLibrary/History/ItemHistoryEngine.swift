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
    func restoreItemVersion(
        vault: String, item: TeamLibraryItemRef, digest: String, currentDigest: String?
    ) async throws -> TeamPublishInfo
    func clearItemHistory(vault: String, item: TeamLibraryItemRef) async throws
    func clearVaultHistory(vault: String) async throws
    func deletedVaultItems(vault: String) async throws -> [DeletedVaultItemInfo]
}

// One item's versions beside the vault's copy of it, as this Mac last read it.
internal struct ItemHistoryRead: Equatable, Sendable {
    var info: ItemHistoryInfo
    // This Mac's own copy, which keeps the old value of a change that waits for approval or was refused here.
    var local: TeamLibraryItemInfo?
    // The pass before the read failed, so the vault's copy may be out of date.
    var mayBeOld = false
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
