//
//  TeamLibraryVault.swift
//  TablePro
//

import Foundation
import TableProFFI

// Vaults of one team can share a name. All but the first of them get a number, in the order of their ids, so every
// computer that sees the same vaults gives the same one.
internal enum VaultTitles {
    static func of(_ vaults: [(id: String, name: String, isFirst: Bool)]) -> [String: String] {
        var taken = Set(vaults.map { $0.name.lowercased() })
        var given: Set<String> = []
        var titles: [String: String] = [:]
        for vault in vaults.sorted(by: { ($0.isFirst ? 0 : 1, $0.id) < ($1.isFirst ? 0 : 1, $1.id) }) {
            var title = vault.name
            if !given.insert(vault.name.lowercased()).inserted {
                var number = 2
                while taken.contains("\(vault.name) (\(number))".lowercased()) { number += 1 }
                title = "\(vault.name) (\(number))"
                taken.insert(title.lowercased())
            }
            titles[vault.id] = title
        }
        return titles
    }

    static func of(_ vaults: [VaultInfo]) -> [String: String] {
        of(vaults.map { (id: $0.id, name: $0.name, isFirst: $0.isFirst) })
    }

    static func of(_ scopes: [TeamLibraryTeamInfo], unnamed: String) -> [String: String] {
        var titles: [String: String] = [:]
        for (teamID, vaults) in Dictionary(grouping: scopes, by: { $0.vaultOf ?? $0.teamId }) {
            let teamName = scopes.first { $0.teamId == teamID }?.name
            let named = of(vaults.map {
                (id: $0.teamId, name: $0.vaultName ?? teamName ?? $0.name ?? unnamed, isFirst: $0.vaultOf == nil)
            })
            titles.merge(named) { _, last in last }
        }
        return titles
    }
}

// A vault this account is in, as the lists name it (core ADR 0160). A team's first vault has the team's own id.
internal struct TeamLibraryVault: Equatable, Identifiable, Sendable {
    let id: String
    let teamID: String
    let name: String
    // With the team's name once the lists hold more than one team.
    let title: String
    // By role, and while the plan takes changes.
    let canWrite: Bool

    var isFirst: Bool { id == teamID }

    // Empty until some team has a vault besides its first one: the lists then stay as they were.
    static func list(of teams: [TeamLibraryTeamInfo], paused: Set<String> = []) -> [TeamLibraryVault] {
        guard teams.contains(where: { $0.vaultOf != nil }) else { return [] }
        let severalTeams = Set(teams.map { $0.vaultOf ?? $0.teamId }).count > 1
        let unnamed = String(localized: "Unnamed vault")
        let titles = VaultTitles.of(teams, unnamed: unnamed)
        return teams.map { scope in
            let teamID = scope.vaultOf ?? scope.teamId
            let teamName = teams.first { $0.teamId == teamID }?.name ?? scope.name
            let name = titles[scope.teamId] ?? unnamed
            let title: String
            if severalTeams, let teamName, teamName != name {
                title = String(format: String(localized: "%1$@, %2$@", comment: "A vault, then its team"), name, teamName)
            } else {
                title = name
            }
            return TeamLibraryVault(
                id: scope.teamId,
                teamID: teamID,
                name: name,
                title: title,
                canWrite: scope.canWrite && !paused.contains(scope.teamId)
            )
        }
        .sorted { ($0.title.localizedLowercase, $0.id) < ($1.title.localizedLowercase, $1.id) }
    }
}

// A scope of the library and the team it is of.
internal struct TeamLibraryScope: Equatable, Identifiable, Sendable {
    let id: String
    let teamID: String
    let name: String
    let teamName: String
    // The plan or the server's license ended: what is here stays readable and takes no change.
    let isPaused: Bool

    static func list(of teams: [TeamLibraryTeamInfo], paused: Set<String> = []) -> [TeamLibraryScope] {
        let unnamed = String(localized: "Unnamed team")
        let titles = VaultTitles.of(teams, unnamed: unnamed)
        return teams.map { scope in
            let teamID = scope.vaultOf ?? scope.teamId
            let teamName = teams.first { $0.teamId == teamID }?.name ?? scope.name ?? unnamed
            return TeamLibraryScope(
                id: scope.teamId,
                teamID: teamID,
                name: titles[scope.teamId] ?? teamName,
                teamName: teamName,
                isPaused: paused.contains(scope.teamId)
            )
        }
    }
}
