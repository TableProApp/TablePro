//
//  VaultSettings.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProFFI

// New Vault… is asked for in File > Vault, in the welcome window and on a team's page, and shows in Settings, where the
// vault's page opens after it.
@MainActor
internal final class NewVaultRequests: ObservableObject {
    struct Request: Identifiable, Equatable {
        let teams: [VaultTeam]
        let teamID: String
        var id: String { teamID }
    }

    static let shared = NewVaultRequests()

    @Published var request: Request?
}

@MainActor
internal enum VaultSettings {
    static func location(vault id: String, name: String, team: VaultTeam) -> SettingsLocation {
        SettingsLocation(pane: .account, routes: [
            .page(.accountTeams),
            .team(id: team.id, name: team.name),
            .vault(id: id, name: name, team: team),
        ])
    }

    static func open(vault id: String, name: String, teamID: String) {
        let team = TeamVaults.shared.teams.first { $0.id == teamID }
            ?? VaultTeam(id: teamID, name: String(localized: "Unnamed team"))
        let current = TeamVaults.shared.titles(of: teamID)[id] ?? name
        WindowOpener.shared.openSettings(location(vault: id, name: current, team: team))
    }

    // `teamID` is the team the person asked from, when that one takes another vault.
    static func requestNewVault(in teamID: String? = nil) {
        let teams = TeamVaults.shared.teamsToMakeIn
        guard let team = teams.first(where: { $0.id == teamID }) ?? teams.first else { return }
        requestNewVault(in: team)
    }

    // From the team's own page, also for someone who is in none of its vaults, whose library doesn't name the team.
    static func requestNewVault(in team: VaultTeam) {
        guard let request = newVaultRequest(in: team, of: .shared) else { return }
        WindowOpener.shared.openSettings(SettingsLocation(pane: .account, routes: [
            .page(.accountTeams),
            .team(id: team.id, name: team.name),
        ]))
        NewVaultRequests.shared.request = request
    }

    static func newVaultRequest(in team: VaultTeam, of vaults: TeamVaults) -> NewVaultRequests.Request? {
        guard vaults.canMake(in: team.id) else { return nil }
        let teams = vaults.teamsToMakeIn
        return NewVaultRequests.Request(teams: teams.contains { $0.id == team.id } ? teams : [team] + teams, teamID: team.id)
    }
}

// The vaults on a team's page. Nothing shows while the team has one and can't make another.
internal struct TeamVaultsSection: View {
    let team: VaultTeam
    @ObservedObject var vaults: TeamVaults

    var body: some View {
        if vaults.offersVaults(team.id), let list = vaults.lists[team.id] {
            let titles = vaults.titles(of: team.id)
            Section {
                ForEach(list.vaults, id: \.id) { vault in
                    let title = titles[vault.id] ?? vault.name
                    SettingsDrillRow(
                        route: SettingsRoute.vault(id: vault.id, name: title, team: team),
                        name: title,
                        detail: Self.detail(of: vault)
                    )
                }
                if vaults.canMake(in: team.id) {
                    Button(String(localized: "New Vault…")) { VaultSettings.requestNewVault(in: team) }
                        .accessibilityIdentifier("team-new-vault")
                }
            } header: {
                Text("Vaults")
            } footer: {
                if let limit = Self.reachedLimit(of: list) {
                    FormFooter { Text(verbatim: VaultText.limitNote(limit, team: team.name)) }
                } else if vaults.isPaused(team.id) {
                    FormFooter { Text(verbatim: list.canMake ? VaultText.pausedListNote : TeamLibrarySyncDescription.pausedNote) }
                }
            }
        } else if let failure = vaults.listFailure(of: team.id) {
            VaultLoadFailureSection(title: String(localized: "Vaults"), failure: failure) {
                Task { _ = try? await vaults.load(team.id) }
            }
        }
    }

    static func reachedLimit(of list: TeamVaultsInfo) -> UInt32? {
        guard !list.canMake, let limit = list.limit, list.vaults.count >= Int(limit) else { return nil }
        return limit
    }

    static func detail(of vault: VaultInfo) -> String {
        let people = vault.people.count == 1
            ? String(localized: "1 person")
            : String(format: String(localized: "%lld people"), Int64(vault.people.count))
        let role = vault.people.first(where: \.person.isSelf).map(VaultText.permission)
            ?? vault.role.map(VaultText.roleName)
            ?? String(localized: "You're not in it")
        return String(format: String(localized: "%1$@, %2$@"), role, people)
    }
}
