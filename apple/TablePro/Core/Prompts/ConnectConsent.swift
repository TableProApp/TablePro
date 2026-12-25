//
//  ConnectConsent.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit

// Everything a connect still has to ask about, read at one moment, so one answer covers exactly what was on screen.
internal struct ConnectConsentRequest: Equatable {
    let connection: DatabaseConnection
    let destination: ConnectionDestination
    let localCredential: PendingLocalCredential?
    let envVars: EnvVarReferenceQuestion?
    let script: PreConnectScriptQuestion?
    let extensions: [LoadableExtension]

    // In the order the questions are asked one by one.
    var kinds: [ConnectConsentKind] {
        var kinds: [ConnectConsentKind] = []
        if localCredential != nil { kinds.append(.localCredential) }
        if envVars != nil { kinds.append(.envVarReferences) }
        if script != nil { kinds.append(.preConnectScript) }
        if !extensions.isEmpty { kinds.append(.extensions) }
        return kinds
    }
}

// One call for every question a person's connect asks before it starts, so no route skips one. A connect that asks for
// one thing asks in that thing's own words; one that asks for several shows them together, with one answer for all.
@MainActor
internal enum ConnectConsent {
    internal typealias AskTogether = @MainActor (ConnectConsentRequest) async -> ConsentAnswer

    internal static func requiresPrompt(for connection: DatabaseConnection, manager: DatabaseManager = .shared) -> Bool {
        connection.hasPreConnectScript
            || !LoadableExtensionGate.pendingApproval(for: connection).isEmpty
            || manager.envVarReferenceConsent.requiresApproval(connection)
            || manager.localCredentialConsent.requiresApproval(connection)
    }

    internal static func confirmIfNeeded(
        for connection: DatabaseConnection,
        manager: DatabaseManager = .shared
    ) async -> Bool {
        await declined(for: connection, manager: manager) == nil
    }

    // What the person did not allow, so the window can say what it did not do.
    internal static func declined(
        for connection: DatabaseConnection,
        manager: DatabaseManager = .shared,
        extensionApprovals: LoadableExtensionApprovalStore = .shared,
        askTogether: AskTogether = { await AlertHelper.runConnectConsent($0) }
    ) async -> ConnectConsentKind? {
        if case .live = manager.connectionState(connection.id) { return nil }
        var request = await pending(for: connection, manager: manager, extensionApprovals: extensionApprovals)
        while request.kinds.count > 1 {
            guard await askTogether(request) == .approved else {
                manager.preConnectScriptConsent.withdrawApproval(for: connection.id)
                return .several
            }
            // Read again: an SSH profile or `~/.ssh/config` that changed under the sheet is not what the person read.
            let current = await pending(for: connection, manager: manager, extensionApprovals: extensionApprovals)
            if current == request {
                approve(request, manager: manager, extensionApprovals: extensionApprovals)
                return nil
            }
            request = current
        }
        return await declinedAlone(for: connection, manager: manager, extensionApprovals: extensionApprovals)
    }

    private static func pending(
        for connection: DatabaseConnection,
        manager: DatabaseManager,
        extensionApprovals: LoadableExtensionApprovalStore
    ) async -> ConnectConsentRequest {
        let localCredential = await manager.localCredentialConsent.pending(connection)
        return ConnectConsentRequest(
            connection: connection,
            destination: connection.dialedDestination,
            localCredential: localCredential,
            envVars: manager.envVarReferenceConsent.pending(connection),
            script: PreConnectScriptConsent.question(for: connection),
            extensions: LoadableExtensionGate.pendingApproval(for: connection, approvals: extensionApprovals)
        )
    }

    // Records nothing unless every item was allowed, in one step with no suspension after the read that matched.
    private static func approve(
        _ request: ConnectConsentRequest,
        manager: DatabaseManager,
        extensionApprovals: LoadableExtensionApprovalStore
    ) {
        let connection = request.connection
        if let localCredential = request.localCredential {
            manager.localCredentialConsent.approve(localCredential, for: connection)
        }
        if request.envVars != nil {
            manager.envVarReferenceConsent.approve(connection)
        }
        if let script = request.script {
            manager.preConnectScriptConsent.approve(script, for: connection.id)
        }
        extensionApprovals.approve(request.extensions, for: connection.id)
    }

    // Each check asks for itself, so anything that turned up since the read above is still asked about.
    private static func declinedAlone(
        for connection: DatabaseConnection,
        manager: DatabaseManager,
        extensionApprovals: LoadableExtensionApprovalStore
    ) async -> ConnectConsentKind? {
        guard await manager.localCredentialConsent.confirm(connection) else { return .localCredential }
        guard await manager.envVarReferenceConsent.confirm(connection) else { return .envVarReferences }
        // Late, so the script approval's lifetime does not run down while the prompts before it are open.
        let scriptConsent = manager.preConnectScriptConsent
        guard await scriptConsent.confirm(connection) else { return .preConnectScript }
        guard await LoadableExtensionPrompt.confirmIfNeeded(for: connection, approvals: extensionApprovals) else {
            scriptConsent.withdrawApproval(for: connection.id)
            return .extensions
        }
        return nil
    }
}
