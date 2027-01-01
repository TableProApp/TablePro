//
//  WelcomeViewModel+TeamLibrary.swift
//  TablePro
//

import AppKit
import TableProFFI
import TableProUIModels

extension WelcomeViewModel {
    func publishConnectionsToTeamLibrary(_ connectionsToPublish: [DatabaseConnection], teamID: String) {
        guard !connectionsToPublish.isEmpty else { return }

        let library = TeamLibrary.shared
        let destination = library.destination(teamID)
        let team = library.writableTeams.first { $0.id == teamID }
        Task { @MainActor in
            let outcome = await Self.publishConnections(
                connectionsToPublish,
                to: destination,
                through: library,
                confirm: { connections in
                    await Self.confirmPublishToTeamLibrary(connections, team: team, namesVault: !library.vaults.isEmpty)
                }
            )
            await TeamLibraryPublishing.present(outcome) {
                self.activeSheet = .teamLibraryConflicts
            }
        }
    }

    // The form opens on the team's copy with what its envelopes hold, so the person sees the password the team uses.
    func editTeamConnection(rowID: UUID) {
        let library = TeamLibrary.shared
        guard let original = library.content.connection(rowID: rowID), library.editableTeamIDs.contains(original.teamID) else { return }
        let destination = library.destination(original.teamID)
        Task { @MainActor in
            let secrets = await library.secrets(for: original)
            TeamCopyEditStage.shared.stage(TeamCopyTarget(original: original, secrets: secrets, destination: destination))
            WindowOpener.shared.openTeamConnectionForm(teamID: original.teamID, itemID: original.id)
        }
    }

    var editableTeamConnectionIds: Set<UUID> {
        let library = TeamLibrary.shared
        return Set(library.content.connections.filter { library.editableTeamIDs.contains($0.teamID) }.map(\.connection.id))
    }

    var historyConnectionIds: Set<UUID> {
        let library = TeamLibrary.shared
        let vaults = library.historyVaultIDs
        return Set(library.content.connections.filter { vaults.contains($0.teamID) }.map(\.connection.id))
    }

    // The one selected team connection whose vault keeps earlier versions.
    var historyConnectionID: UUID? {
        let resolved = resolve(selection)
        guard resolved.savedConnectionIds.isEmpty, resolved.groupIds.isEmpty, resolved.sharedConnectionIds.count == 1,
              let id = resolved.sharedConnectionIds.first, historyConnectionIds.contains(id)
        else { return nil }
        return id
    }

    func showHistory(ofTeamConnection rowID: UUID) {
        let library = TeamLibrary.shared
        guard let held = library.content.connection(rowID: rowID) else { return }
        activeSheet = .itemHistory(library.historyTarget(
            TeamLibraryItemRef(kind: .connection, id: held.id),
            in: held.teamID,
            name: held.connection.name
        ))
    }

    func deleteTeamConnections(rowIDs: [UUID]) {
        let library = TeamLibrary.shared
        let connections = rowIDs.compactMap { library.content.connection(rowID: $0) }
        let request = TeamLibraryDeletion.Request.connections(
            connections,
            teamName: { library.teamName(of: $0) },
            restores: { library.restoresDeleted($0.reference, in: $0.teamID) }
        )
        TeamLibraryDeletion.run(request, showConflicts: { [weak self] in
            self?.activeSheet = .teamLibraryConflicts
        })
    }

    func presentTeamLibraryConflicts() {
        guard !TeamLibrary.shared.conflicts.conflicts.isEmpty else { return }
        activeSheet = .teamLibraryConflicts
    }

    static func publishConnections(
        _ connections: [DatabaseConnection],
        to destination: TeamLibraryDestination,
        through library: TeamLibrary,
        confirm: @MainActor ([DatabaseConnection]) async -> Bool,
        refuse: @MainActor ([DatabaseConnection]) async -> Void = { refuseTunnels(of: $0) }
    ) async -> TeamLibraryPublishOutcome {
        let refused = connectionsWithRefusedTunnels(connections)
        guard refused.isEmpty else {
            await refuse(refused)
            return .declined
        }
        guard await confirm(connections) else { return .declined }
        do throws(TeamLibraryPublishError) {
            return .finished(try await library.publishConnections(connections, to: destination))
        } catch {
            return .ended(by: error)
        }
    }

    // Every member's core hides a team copy whose preset it refuses, so such a copy would vanish once published.
    static func connectionsWithRefusedTunnels(_ connections: [DatabaseConnection]) -> [DatabaseConnection] {
        connections.filter { connection in
            guard let config = connection.resolvedTunnelCommandConfig, config.method != .custom else { return false }
            return !TunnelCommandBuilder.teamValidationIssues(for: config).isEmpty
        }
    }

    static func refuseTunnels(of connections: [DatabaseConnection]) {
        let names = ListFormatter.localizedString(byJoining: connections.map(\.name))
        AlertHelper.showError(
            ErrorPresentation(
                title: String(localized: "Couldn't Publish to the Team Library"),
                message: String(
                format: String(localized: "The tunnel command of %@ has a value your teammates' Macs would refuse."),
                names
            ),
                recoverySuggestion: String(
                localized: "Edit the connection and use an instance ID such as i-0123456789abcdef0, or a tag, then publish again."
            )
            ),
            window: NSApp.keyWindow
        )
    }

    private static func confirmPublishToTeamLibrary(
        _ connections: [DatabaseConnection],
        team: TeamLibraryTeam?,
        namesVault: Bool
    ) async -> Bool {
        let vault = namesVault ? team?.name : nil
        return await AlertHelper.confirm(
            title: teamLibraryPublishConfirmationTitle(for: connections, vault: vault),
            message: TeamLibraryPublishing.confirmation(
                teamLibraryPublishConfirmationMessage(syncsPasswords: team?.syncsPasswords ?? true, vault: vault),
                createsKeys: team?.createsKeys ?? false
            ),
            confirmButton: String(localized: "Publish")
        )
    }

    static func teamLibraryPublishConfirmationMessage(syncsPasswords: Bool, vault: String? = nil) -> String {
        if let vault {
            let format = syncsPasswords
                ? String(
                    localized: """
                        Everyone in “%@” will see the host, port, user, database, SSH and tunnel settings, and can use the \
                        passwords, which are encrypted so only the people in the vault can read them. Publishing again \
                        updates the vault's copy.
                        """
                )
                : String(
                    localized: """
                        Everyone in “%@” will see the host, port, user, database, SSH and tunnel settings. Publishing again \
                        updates the vault's copy. Your team doesn't sync passwords, so they are not included.
                        """
                )
            return String(format: format, vault)
        }
        return syncsPasswords
            ? String(
                localized: """
                    Everyone on your team will see the host, port, user, database, SSH and tunnel settings, and can use the \
                    passwords, which are encrypted so only the team's members can read them. Publishing again \
                    updates the team's copy.
                    """
            )
            : String(
                localized: """
                    Everyone on your team will see the host, port, user, database, SSH and tunnel settings. Publishing again \
                    updates the team's copy. Your team doesn't sync passwords, so they are not included.
                    """
            )
    }

    static func teamLibraryPublishConfirmationTitle(for connections: [DatabaseConnection], vault: String? = nil) -> String {
        if let vault {
            guard connections.count == 1, let connection = connections.first else {
                return String(format: String(localized: "Publish %1$lld Connections to “%2$@”?"), Int64(connections.count), vault)
            }
            return String(format: String(localized: "Publish “%1$@” to “%2$@”?"), connection.name, vault)
        }
        guard connections.count == 1, let connection = connections.first else {
            return String(format: String(localized: "Publish %d Connections to Your Team?"), connections.count)
        }
        return String(format: String(localized: "Publish “%@” to Your Team?"), connection.name)
    }
}
