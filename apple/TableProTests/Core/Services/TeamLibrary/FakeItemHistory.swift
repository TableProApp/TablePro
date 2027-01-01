//
//  FakeItemHistory.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProFFI

// A vault's versions as the core would answer them, and what each call was asked.
final class FakeItemHistory: @unchecked Sendable {
    enum Call: Equatable {
        case versions(TeamLibraryItemRef)
        case restore(TeamLibraryItemRef, digest: String, currentDigest: String?)
        case clear(TeamLibraryItemRef)
        case clearVault
        case deleted
    }

    struct State {
        var access = ItemHistoryAccessTag.available(canRestore: true, canClear: true, canClearVault: true)
        var info = ItemHistoryFixture.info(nil)
        var deleted: [DeletedVaultItemInfo] = []
        var restoreAnswer = TeamPublishInfo(edits: 1, conflicts: 0, unsent: 0, problem: nil)
        // What the server answers the versions with once a restore went out.
        var versionsFailureAfterRestore: CoreError?
        // What the vault has once a restore was asked for, refused or not.
        var infoAfterRestore: ItemHistoryInfo?
        // A failure per call name, thrown until it is cleared.
        var failures: [String: CoreError] = [:]
        // Thrown by the next clears, one each.
        var clearRefusals: [CoreError] = []
        var calls: [Call] = []
    }

    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    var calls: [Call] { state.withLockUnchecked { $0.calls } }

    func update(_ change: (inout State) -> Void) {
        state.withLockUnchecked { change(&$0) }
    }

    fileprivate func take<Value>(_ name: String, _ call: Call?, _ value: (inout State) throws -> Value) throws -> Value {
        try state.withLockUnchecked { state in
            if let call { state.calls.append(call) }
            if name == "restore", let info = state.infoAfterRestore { state.info = info }
            if let failure = state.failures[name] { throw failure }
            return try value(&state)
        }
    }
}

extension FakeTeamLibraryEngine {
    func itemHistoryAccess(vault: String) async throws -> ItemHistoryAccessTag {
        try signedIn()
        return try versionBook.take("access", nil) { $0.access }
    }

    func itemVersions(vault: String, item: TeamLibraryItemRef) async throws -> ItemHistoryInfo {
        try signedIn()
        return try versionBook.take("versions", .versions(item)) { $0.info }
    }

    func restoreItemVersion(
        vault: String, item: TeamLibraryItemRef, digest: String, currentDigest: String?
    ) async throws -> TeamPublishInfo {
        try signedIn()
        return try versionBook.take("restore", .restore(item, digest: digest, currentDigest: currentDigest)) { state in
            if let failure = state.versionsFailureAfterRestore { state.failures["versions"] = failure }
            return state.restoreAnswer
        }
    }

    func clearItemHistory(vault: String, item: TeamLibraryItemRef) async throws {
        try signedIn()
        try versionBook.take("clear", .clear(item)) { state in
            guard !state.clearRefusals.isEmpty else { return }
            throw state.clearRefusals.removeFirst()
        }
    }

    func clearVaultHistory(vault: String) async throws {
        try signedIn()
        try versionBook.take("clearVault", .clearVault) { _ in }
    }

    func deletedVaultItems(vault: String) async throws -> [DeletedVaultItemInfo] {
        try signedIn()
        return try versionBook.take("deleted", .deleted) { $0.deleted }
    }
}

enum ItemHistoryFixture {
    static let query = TeamLibraryItemRef(kind: .query, id: "q1")

    static func digest(of current: TeamLibraryItemInfo?) -> String? { current.map { "now \($0.fieldsJson)" } }

    static func info(
        _ current: TeamLibraryItemInfo?,
        unsentEdit: Bool = false,
        versions: [ItemVersionInfo] = []
    ) -> ItemHistoryInfo {
        ItemHistoryInfo(current: current, currentDigest: digest(of: current), unsentEdit: unsentEdit, versions: versions)
    }

    static func queryItem(_ text: String, name: String = "Orders", folder: String? = nil) -> TeamLibraryItemInfo {
        var fields: [String: Any] = ["name": name, "query": text, "sort_order": 0]
        fields["folder_client_id"] = folder
        return TeamLibraryFixture.item(.query, "q1", fields)
    }

    static func connectionItem(_ fields: [String: Any]) -> TeamLibraryItemInfo {
        let base: [String: Any] = ["name": "Prod", "type": "PostgreSQL", "host": "db.internal", "port": 5_432, "username": "app"]
        return TeamLibraryFixture.item(.connection, "c1", base.merging(fields) { $1 })
    }

    static func version(
        _ number: UInt64,
        _ item: TeamLibraryItemInfo?,
        state: ItemVersionStateTag = .readable,
        writtenBy: VaultPersonInfo? = VaultPersonInfo(account: "acct_an", name: "An", email: nil, isSelf: false),
        deviceName: String? = nil,
        thisDevice: Bool = false,
        asksPassword: Bool = false
    ) -> ItemVersionInfo {
        ItemVersionInfo(
            version: number,
            writtenAtMs: 1_798_000_000_000,
            writtenBy: writtenBy,
            deviceName: deviceName,
            thisDevice: thisDevice,
            state: state,
            item: item,
            digest: item == nil ? nil : "d\(number)",
            asksPassword: asksPassword
        )
    }
}
