//
//  TeamLibraryVault.swift
//  TablePro
//

import Foundation
import TableProFFI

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
        return teams.map { scope in
            let teamID = scope.vaultOf ?? scope.teamId
            let teamName = teams.first { $0.teamId == teamID }?.name ?? scope.name
            let name = scope.vaultName ?? teamName ?? String(localized: "Unnamed vault")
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
        teams.map { scope in
            let teamID = scope.vaultOf ?? scope.teamId
            let teamName = teams.first { $0.teamId == teamID }?.name ?? scope.name ?? String(localized: "Unnamed team")
            return TeamLibraryScope(
                id: scope.teamId,
                teamID: teamID,
                name: scope.vaultName ?? teamName,
                teamName: teamName,
                isPaused: paused.contains(scope.teamId)
            )
        }
    }
}
