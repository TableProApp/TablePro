//
//  FakeTeamVaultsService.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProFFI
import TableProTestSupport

enum TeamVaultFixtures {
    static let team = VaultTeam(id: TeamKeysFixtures.teamID, name: "Acme")
    static let vault = "team_01jbvh7pn9e3sv4bzq4rqk4kzh"

    static func person(_ account: String, _ name: String?, isSelf: Bool = false) -> VaultPersonInfo {
        VaultPersonInfo(account: account, name: name, email: nil, isSelf: isSelf)
    }

    static let mina = person("mina", "Mina")
    static let ana = person(TeamKeysFixtures.ana, "Ana")
    static let bo = person(TeamKeysFixtures.bo, "Bo")
    static let you = person(TeamKeysFixtures.you, "You Person", isSelf: true)

    static func member(_ person: VaultPersonInfo, _ role: TeamRoleTag, hasSeat: Bool = true, hasKeys: Bool = true) -> VaultMemberInfo {
        VaultMemberInfo(person: person, role: role, hasSeat: hasSeat, hasKeys: hasKeys)
    }

    static func first(role: TeamRoleTag? = .admin) -> VaultInfo {
        VaultInfo(
            id: team.id,
            name: "Everyone",
            isFirst: true,
            role: role,
            people: [member(mina, .owner), member(you, .admin), member(ana, .editor), member(bo, .member)],
            madeBy: nil,
            hasKey: true,
            canDelete: false
        )
    }

    static func production(
        role: TeamRoleTag? = .admin,
        people: [VaultMemberInfo]? = nil,
        canDelete: Bool = false
    ) -> VaultInfo {
        VaultInfo(
            id: vault,
            name: "Production",
            isFirst: false,
            role: role,
            people: people ?? [member(mina, .owner)] + (role.map { [member(you, $0)] } ?? []) + [member(ana, .editor)],
            madeBy: you,
            hasKey: true,
            canDelete: canDelete
        )
    }

    static func scope(isPaused: Bool) -> TeamLibraryScope {
        TeamLibraryScope(id: team.id, teamID: team.id, name: "Everyone", teamName: team.name, isPaused: isPaused)
    }

    static func teamPerson(_ person: VaultPersonInfo, _ role: TeamRoleTag?, hasSeat: Bool = true) -> TeamPerson {
        TeamPerson(person: person, role: role, hasSeat: hasSeat)
    }

    // Without `team` the member list wasn't read.
    static func list(_ vaults: [VaultInfo], canMake: Bool = true, team: [TeamPerson]? = nil) -> TeamVaultsInfo {
        TeamVaultsInfo(
            vaults: vaults,
            limit: 20,
            canMake: canMake,
            teamPeople: team?.map { TeamPersonInfo(person: $0.person, role: $0.role, hasSeat: $0.hasSeat) }
        )
    }
}

final class FakeTeamVaultsService: TeamVaultsService, @unchecked Sendable {
    enum Call: Equatable {
        case make(team: String, name: String, owner: VaultPersonInfo?)
        case rename(vault: String, name: String)
        case put(vault: String, account: String, role: TeamRoleTag)
        case remove(vault: String, account: String, knowing: Bool)
        case delete(vault: String)
        case requestKey(vault: String, owner: VaultPersonInfo?)
    }

    struct State {
        var lists: [String: TeamVaultsInfo] = [:]
        var key: VaultKeyInfo?
        var isOnlyHolder = false
        var removalRisk: VaultRemovalRisk?
        // Holds the named call until it opens.
        var callGates: [String: AsyncGate] = [:]
        // A failure per call name, or per "put <account>", thrown until it is cleared.
        var failures: [String: CoreError] = [:]
        var calls: [Call] = []
        var reads = 0
        var listGate: AsyncGate?
    }

    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    init(_ vaults: [VaultInfo] = [TeamVaultFixtures.first(), TeamVaultFixtures.production()], canMake: Bool = true) {
        update { $0.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(vaults, canMake: canMake) }
    }

    func update(_ change: (inout State) -> Void) {
        state.withLockUnchecked { change(&$0) }
    }

    func read<Value>(_ value: (State) -> Value) -> Value {
        state.withLockUnchecked { value($0) }
    }

    var calls: [Call] { read(\.calls) }

    private func answer<Value>(_ name: String, call: Call? = nil, _ value: (inout State) throws -> Value) throws -> Value {
        try state.withLockUnchecked { state in
            if let call { state.calls.append(call) }
            if let failure = state.failures[name] { throw failure }
            return try value(&state)
        }
    }

    func teamVaults(team: String) async throws -> TeamVaultsInfo {
        let (list, gate) = try answer("teamVaults") { state in
            state.reads += 1
            let gate = state.listGate
            state.listGate = nil
            return (state.lists[team], gate)
        }
        await gate?.wait()
        guard let list else { throw TeamKeysFixtures.failure("sync.not_found") }
        return list
    }

    func makeVault(team: String, name: String, owner: VaultPersonInfo?) async throws -> String {
        await read({ $0.callGates["makeVault"] })?.wait()
        return try answer("makeVault", call: .make(team: team, name: name, owner: owner)) { _ in TeamVaultFixtures.vault }
    }

    func renameVault(vault: String, name: String) async throws {
        try answer("renameVault", call: .rename(vault: vault, name: name)) { state in
            Self.change(&state, vault) { $0.name = name }
        }
    }

    func putVaultPerson(vault: String, person: VaultPersonInfo, role: TeamRoleTag) async throws -> VaultAddedTag {
        let account = person.account
        if let failure = read({ $0.failures["put \(account)"] }) { throw failure }
        await read({ $0.callGates["putVaultPerson"] })?.wait()
        return try answer("putVaultPerson", call: .put(vault: vault, account: account, role: role)) { state in
            Self.change(&state, vault) { held in
                if let index = held.people.firstIndex(where: { $0.person.account == account }) {
                    held.people[index].role = role
                }
            }
            return .keyFollows
        }
    }

    func removalRisk(vault: String, account: String) async throws -> VaultRemovalRisk? {
        try answer("removalRisk") { $0.removalRisk }
    }

    func removeVaultPerson(vault: String, account: String, knowing: Bool) async throws {
        await read({ $0.callGates["removeVaultPerson"] })?.wait()
        try answer("removeVaultPerson", call: .remove(vault: vault, account: account, knowing: knowing)) { state in
            if !knowing, state.isOnlyHolder || state.removalRisk != nil {
                throw TeamKeysFixtures.failure("sync.vault_key_at_risk")
            }
            Self.change(&state, vault) { held in held.people.removeAll { $0.person.account == account } }
        }
    }

    func onlyThisAccountHasVaultKey(vault: String) async throws -> Bool {
        await read({ $0.callGates["onlyThisAccountHasVaultKey"] })?.wait()
        return try answer("onlyThisAccountHasVaultKey") { $0.isOnlyHolder }
    }

    func deleteVault(vault: String) async throws {
        await read({ $0.callGates["deleteVault"] })?.wait()
        try answer("deleteVault", call: .delete(vault: vault)) { state in
            state.lists = state.lists.mapValues { list in
                var left = list
                left.vaults.removeAll { $0.id == vault }
                return left
            }
        }
    }

    func vaultKey(vault: String) async throws -> VaultKeyInfo? {
        try answer("vaultKey") { $0.key }
    }

    func requestVaultKey(vault: String, owner: VaultPersonInfo?) async throws -> VaultKeyInfo {
        try answer("requestVaultKey", call: .requestKey(vault: vault, owner: owner)) { state in
            state.key = .starting(wait: .pass)
            return .starting(wait: .pass)
        }
    }

    private static func change(_ state: inout State, _ vault: String, _ change: (inout VaultInfo) -> Void) {
        for (team, list) in state.lists {
            guard let index = list.vaults.firstIndex(where: { $0.id == vault }) else { continue }
            var changed = list
            change(&changed.vaults[index])
            state.lists[team] = changed
        }
    }
}
