//
//  ConnectionTransactionBar.swift
//  TablePro
//

import AppKit
import SwiftUI

/// What one hold's row says, kept apart from the view so the wording is pinned by a test.
internal struct ConnectionTransactionBarContent: Equatable {
    static let openSymbolName = "hourglass"
    static let abortedSymbolName = NoticeSeverity.error.symbolName

    let isAborted: Bool
    let title: String
    let subtitle: String
    let accessibilityLabel: String
    let offersCommit: Bool

    var symbolName: String {
        isAborted ? Self.abortedSymbolName : Self.openSymbolName
    }

    init(isAborted: Bool, connectionName: String, database: String?, effectiveSafeModeLevel: SafeModeLevel) {
        self.isAborted = isAborted
        let database = database.flatMap { $0.isEmpty ? nil : $0 }
        if isAborted {
            title = String(localized: "Transaction Failed")
            subtitle = String(localized: "Roll it back to continue.")
            accessibilityLabel = database.map {
                String(
                    format: String(localized: "Transaction failed on %1$@, %2$@. Roll it back to continue."),
                    $0,
                    connectionName
                )
            } ?? String(format: String(localized: "Transaction failed on %@. Roll it back to continue."), connectionName)
            offersCommit = false
            return
        }
        title = String(localized: "Transaction Open")
        subtitle = database ?? connectionName
        accessibilityLabel = database.map {
            String(format: String(localized: "Transaction open on %1$@, %2$@"), $0, connectionName)
        } ?? String(format: String(localized: "Transaction open on %@"), connectionName)
        offersCommit = ConnectionTransactionActions.offersCommit(.open, effectiveLevel: effectiveSafeModeLevel)
    }
}

// One notice per hold, above every tab of the connection, while one of its session connections holds a transaction.
internal struct ConnectionTransactionNotices: View {
    let connectionId: UUID
    @ObservedObject var transactions: SessionTransactionTracker
    let databaseManager: DatabaseManager

    @State private var actingOn: SessionTransactionTracker.Key?

    var body: some View {
        let holds = transactions.holds(for: connectionId)
        if let session = databaseManager.session(for: connectionId), !holds.isEmpty {
            VStack(spacing: 0) {
                ForEach(holds) { hold in
                    notice(hold, content: content(for: hold, in: session))
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("connection-transaction-bar")
        }
    }

    private func content(for hold: SessionTransactionTracker.Hold, in session: ConnectionSession) -> ConnectionTransactionBarContent {
        ConnectionTransactionBarContent(
            isAborted: hold.state == .aborted,
            connectionName: session.connection.name,
            database: hold.key.lane ?? namedDatabase(of: session),
            effectiveSafeModeLevel: ExecutionGateProvider.effectiveSafeModeLevel(for: connectionId, in: databaseManager)
        )
    }

    // SQLite, DuckDB and other single-file engines name no database the server knows.
    private func namedDatabase(of session: ConnectionSession) -> String? {
        guard PluginManager.shared.supportsDatabaseSwitching(for: session.connection.type) else { return nil }
        return session.resolvedBrowseDatabase
    }

    private func notice(_ hold: SessionTransactionTracker.Hold, content: ConnectionTransactionBarContent) -> some View {
        var actions = [PaneAction(String(localized: "Roll Back"), identifier: "transaction-roll-back") {
            act(on: hold) {
                try await ConnectionTransactionActions.rollBack(hold, databaseManager: databaseManager, window: NSApp.keyWindow)
            }
        }]
        if content.offersCommit {
            actions.append(PaneAction(String(localized: "Commit"), identifier: "transaction-commit") {
                act(on: hold) { try await ConnectionTransactionActions.commit(hold, databaseManager: databaseManager) }
            })
        }
        return NoticeBar(
            severity: content.isAborted ? .error : .info,
            message: content.title,
            detail: content.subtitle,
            actions: actions,
            showsProgress: actingOn == hold.key,
            systemImage: content.symbolName,
            detailLineLimit: 1
        )
        .disabled(actingOn != nil)
        .accessibilityLabel(content.accessibilityLabel)
    }

    private func act(on hold: SessionTransactionTracker.Hold, _ action: @escaping @MainActor () async throws -> Void) {
        actingOn = hold.key
        Task {
            defer { actingOn = nil }
            await ConnectionTransactionActions.perform(window: NSApp.keyWindow, action)
        }
    }
}
