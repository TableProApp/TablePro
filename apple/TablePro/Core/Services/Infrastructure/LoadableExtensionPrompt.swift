//
//  LoadableExtensionPrompt.swift
//  TablePro
//

import AppKit
import Foundation
import TableProPluginKit

// Names each file, since the person is agreeing to run that code.
@MainActor
internal enum LoadableExtensionPrompt {
    internal static func confirmIfNeeded(
        for connection: DatabaseConnection,
        approvals: LoadableExtensionApprovalStore = .shared
    ) async -> Bool {
        let pending = LoadableExtensionGate.pendingApproval(for: connection, approvals: approvals)
        guard !pending.isEmpty else { return true }
        let answer = await AlertHelper.askConsent(
            title: title(for: connection),
            message: message(for: connection, pending: pending),
            confirmButton: String(localized: "Load Extensions"),
            code: [ConsentCode(caption: nil, code: files(pending).joined(separator: "\n"))],
            window: NSApp.keyWindow
        )
        guard answer == .approved else { return false }
        approvals.approve(pending, for: connection.id)
        return true
    }

    internal static func title(for connection: DatabaseConnection) -> String {
        String(format: String(localized: "Load Extensions for “%@”?"), singleLine(connection.name))
    }

    // The paths arrived with the connection, so they go to the revealed accessory, never the message.
    internal static func message(for connection: DatabaseConnection, pending: [LoadableExtension]) -> String {
        let intro = pending.count == 1
            ? String(localized: "This SQLite extension wasn’t added on this Mac.")
            : String(format: String(localized: "These %lld SQLite extensions weren’t added on this Mac."), pending.count)
        let warning = String(
            localized: "An extension runs inside TablePro with full access to your Mac. Load it only if you trust the file."
        )
        return [intro, warning].joined(separator: " ")
    }

    internal static func files(_ pending: [LoadableExtension]) -> [String] {
        pending.map { item in
            guard let entryPoint = item.entryPoint else { return item.path }
            return String(format: String(localized: "%1$@ (entry point %2$@)"), item.path, entryPoint)
        }
    }

    // Text that arrived with the connection may not add lines of its own to a consent alert.
    nonisolated internal static func singleLine(_ text: String) -> String {
        String(String.UnicodeScalarView(text.unicodeScalars.map {
            CharacterSet.controlCharacters.contains($0) || CharacterSet.newlines.contains($0) ? " " : $0
        }))
    }
}

// One call for every question a person's connect asks before it starts, so no route skips one.
@MainActor
internal enum ConnectConsent {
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

    // The first question answered No, so the window can say what it did not do.
    internal static func declined(
        for connection: DatabaseConnection,
        manager: DatabaseManager = .shared
    ) async -> ConnectConsentKind? {
        if case .live = manager.connectionState(connection.id) { return nil }
        // First, so the script approval's lifetime does not run down while these prompts are open.
        guard await manager.localCredentialConsent.confirm(connection) else { return .localCredential }
        guard await manager.envVarReferenceConsent.confirm(connection) else { return .envVarReferences }
        let scriptConsent = manager.preConnectScriptConsent
        guard await scriptConsent.confirm(connection) else { return .preConnectScript }
        guard await LoadableExtensionPrompt.confirmIfNeeded(for: connection) else {
            scriptConsent.withdrawApproval(for: connection.id)
            return .extensions
        }
        return nil
    }
}
