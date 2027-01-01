//
//  TeamVaultsService.swift
//  TablePro
//

import Foundation
import TableProFFI

// This Mac doesn't hold the vault's key, so whoever is removed may be the last one who does.
nonisolated internal struct VaultRemovalRisk: Equatable, Sendable {
    // Who can still confirm this account, whoever is about to be removed included.
    let confirmers: [VaultPersonInfo]
}

// The core's calls on a team's vaults (core ADR 0160, 0163), so the screens run over a fake.
nonisolated internal protocol TeamVaultsService: AnyObject, Sendable {
    func teamVaults(team: String) async throws -> TeamVaultsInfo
    // `owner` as shown here, who gets the vault's key too. Nil when the list didn't load.
    func makeVault(team: String, name: String, owner: VaultPersonInfo?) async throws -> String
    func renameVault(vault: String, name: String) async throws
    func putVaultPerson(vault: String, person: VaultPersonInfo, role: TeamRoleTag) async throws -> VaultAddedTag
    func removalRisk(vault: String, account: String) async throws -> VaultRemovalRisk?
    // `knowing` once the person read what may be lost. Without it the core refuses with `sync.vault_key_at_risk`.
    func removeVaultPerson(vault: String, account: String, knowing: Bool) async throws
    func onlyThisAccountHasVaultKey(vault: String) async throws -> Bool
    func deleteVault(vault: String) async throws
    func vaultKey(vault: String) async throws -> VaultKeyInfo?
    func requestVaultKey(vault: String, owner: VaultPersonInfo?) async throws -> VaultKeyInfo
}

nonisolated private extension VaultPersonInfo {
    var shownAs: ShownAsInfo { ShownAsInfo(name: name, email: email) }
}

internal final class TeamVaultsLiveService: TeamVaultsService {
    static let shared = TeamVaultsLiveService()

    private let service: @Sendable () async throws -> SyncService

    init(service: @escaping @Sendable () async throws -> SyncService = { try await SyncEngineHost.shared.keyService() }) {
        self.service = service
    }

    func teamVaults(team: String) async throws -> TeamVaultsInfo {
        try await service().teamVaults(team: team)
    }

    func makeVault(team: String, name: String, owner: VaultPersonInfo?) async throws -> String {
        try await service().makeVault(team: team, name: name, owner: owner?.shownAs)
    }

    func renameVault(vault: String, name: String) async throws {
        try await service().renameVault(vault: vault, name: name)
    }

    func putVaultPerson(vault: String, person: VaultPersonInfo, role: TeamRoleTag) async throws -> VaultAddedTag {
        try await service().putVaultPerson(
            vault: vault,
            account: person.account,
            role: role,
            shownAs: person.shownAs
        )
    }

    func removalRisk(vault: String, account: String) async throws -> VaultRemovalRisk? {
        try await service().vaultRemovalRisk(vault: vault, account: account).map { VaultRemovalRisk(confirmers: $0.confirmers) }
    }

    func removeVaultPerson(vault: String, account: String, knowing: Bool) async throws {
        try await service().removeVaultPerson(vault: vault, account: account, knowing: knowing)
    }

    func onlyThisAccountHasVaultKey(vault: String) async throws -> Bool {
        try await service().onlyThisAccountHasVaultKey(vault: vault)
    }

    func deleteVault(vault: String) async throws {
        try await service().deleteVault(vault: vault)
    }

    func vaultKey(vault: String) async throws -> VaultKeyInfo? {
        try await service().vaultKey(vault: vault)
    }

    func requestVaultKey(vault: String, owner: VaultPersonInfo?) async throws -> VaultKeyInfo {
        try await service().requestVaultKey(vault: vault, owner: owner?.shownAs)
    }
}
