//
//  WelcomeAlerts.swift
//  TablePro
//

import Foundation
import TableProUIModels

// What Welcome asks before a command that changes the library, and what it says when a connect fails before a window
// could take it. Each question is a command the person chose, so its verb keeps Return (HIG Alerts, the Empty Trash rule).
@MainActor
internal enum WelcomeAlerts {
    static func deleteConnections(_ vm: WelcomeViewModel) -> MessageAlertRequest {
        let confirmation = ConnectionDeleteConfirmation(
            connectionNames: vm.connectionsToDelete.map(\.name),
            deletesLinkedSavedQueries: vm.pendingDeleteHasFavorites
        )
        return .command(confirmation.title, message: confirmation.message, verb: String(localized: "Delete")) {
            vm.deleteSelectedConnections()
        }
    }

    static func deleteGroup(_ group: ConnectionGroup, _ vm: WelcomeViewModel) -> MessageAlertRequest {
        let hasSubgroups = vm.groups.contains { $0.parentId == group.id }
        return .command(
            String(format: String(localized: "Delete “%@”?"), group.name),
            message: hasSubgroups
                ? String(localized: "Its subgroups are deleted too, and all their connections move to the top level.")
                : String(localized: "Its connections move to the top level."),
            verb: String(localized: "Delete")
        ) {
            vm.confirmDeleteGroup()
        }
    }

    static func excludeFromSync(_ vm: WelcomeViewModel) -> MessageAlertRequest {
        let connections = vm.connectionsToExcludeFromSync
        let isTableProSync = vm.excludeFromSyncProvider == .tableproSync
        let title: String
        if connections.count == 1, let name = connections.first?.name {
            title = isTableProSync
                ? String(format: String(localized: "Exclude “%@” from TablePro Sync?"), name)
                : String(format: String(localized: "Exclude “%@” from iCloud Sync?"), name)
        } else {
            title = isTableProSync
                ? String(format: String(localized: "Exclude %lld Connections from TablePro Sync?"), connections.count)
                : String(format: String(localized: "Exclude %lld Connections from iCloud Sync?"), connections.count)
        }
        return .command(
            title,
            message: excludeMessage(count: connections.count, isTableProSync: isTableProSync),
            verb: String(localized: "Exclude")
        ) {
            vm.confirmExcludeFromSync()
        }
    }

    // On TablePro Sync each device keeps its passwords in its own items, so the other devices lose none.
    private static func excludeMessage(count: Int, isTableProSync: Bool) -> String {
        guard isTableProSync else {
            return String(localized: "Saved passwords are removed from iCloud Keychain, and your other devices will need them entered again.")
        }
        return count == 1
            ? String(localized: "It stays on this Mac and stops syncing to your other devices.")
            : String(localized: "They stay on this Mac and stop syncing to your other devices.")
    }

    // The fix keeps the words the connection's own pane uses, such as Sign In with Browser, which `RecoveryAction` lacks.
    static func connectionFailure(_ vm: WelcomeViewModel) -> MessageAlertRequest {
        let message = vm.connectionError ?? ""
        guard let recovery = vm.connectionErrorRecovery else {
            return .failure(ErrorPresentation(title: vm.connectionErrorTitle, message: message))
        }
        return .command(vm.connectionErrorTitle, message: RevealedText(message).plainText, verb: recovery.action.title) {
            ConnectionRecoveryPerformer.perform(recovery.action, for: recovery.connection)
        }
    }
}
