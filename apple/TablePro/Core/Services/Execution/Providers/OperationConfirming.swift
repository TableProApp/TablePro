//
//  OperationConfirming.swift
//  TablePro
//

import AppKit
import TableProPluginKit

internal struct OperationConfirmationRequest: Sendable {
    let sql: String?
    let operationDescription: String
    let connectionId: UUID
    let connectionName: String?
    let databaseType: DatabaseType
    let caller: OperationCaller
    let isDestructive: Bool
    let scope: DatabaseScope?
    let statements: [String]
    let note: String?

    init(
        sql: String?,
        operationDescription: String,
        connectionId: UUID,
        connectionName: String?,
        databaseType: DatabaseType,
        caller: OperationCaller,
        isDestructive: Bool,
        scope: DatabaseScope? = nil,
        statements: [String] = [],
        note: String? = nil
    ) {
        self.sql = sql
        self.operationDescription = operationDescription
        self.connectionId = connectionId
        self.connectionName = connectionName
        self.databaseType = databaseType
        self.caller = caller
        self.isDestructive = isDestructive
        self.scope = scope
        self.statements = statements
        self.note = note
    }
}

internal protocol OperationConfirming: Sendable {
    @MainActor
    func confirm(_ request: OperationConfirmationRequest) async -> Bool
}

// Pure functions of the request, so the wording is tested without presenting anything.
internal enum OperationConfirmationPrompt {
    internal static let confirmTitle = String(localized: "Run")

    // Explicit keys: `String(localized:)` ignores inflection markup in a string built in code.
    internal static func runTitle(statementCount: Int, changesData: Bool) -> String {
        switch (statementCount == 1, changesData) {
        case (true, true):
            String(localized: "Run 1 Statement That Changes Data?")
        case (false, true):
            String(format: String(localized: "Run %lld Statements That Change Data?"), Int64(statementCount))
        case (true, false):
            String(localized: "Run 1 Statement?")
        case (false, false):
            String(format: String(localized: "Run %lld Statements?"), Int64(statementCount))
        }
    }

    internal static func statement(of request: OperationConfirmationRequest) -> String? {
        guard let sql = request.sql?.trimmingCharacters(in: .whitespacesAndNewlines), !sql.isEmpty else {
            return nil
        }
        return sql
    }

    // Every statement the request runs, values written in, or the one statement it grades.
    internal static func statements(of request: OperationConfirmationRequest) -> [String] {
        let shown = request.statements
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard shown.isEmpty else { return shown }
        return statement(of: request).map { [$0] } ?? []
    }

    internal static func subtitle(of request: OperationConfirmationRequest) -> String {
        [
            subtitle(connectionName: request.connectionName, caller: request.caller),
            scopeLine(of: request.scope),
            request.note,
        ].compactMap { $0 }.joined(separator: "\n")
    }

    // A connection reaches many databases, so the person approving reads which one this runs in.
    internal static func scopeLine(of scope: DatabaseScope?) -> String? {
        switch (scope?.namedDatabase, scope?.schema) {
        case (nil, nil):
            return nil
        case (let database?, nil):
            return String(format: String(localized: "Database: %@"), database)
        case (nil, let schema?):
            return String(format: String(localized: "Schema: %@"), schema)
        case (let database?, let schema?):
            return String(format: String(localized: "Database: %1$@, schema: %2$@"), database, schema)
        }
    }

    // Also read by sheets that confirm outside the gate, the table rebuild review among them.
    internal static func subtitle(connectionName: String?, caller: OperationCaller) -> String {
        let connection = connectionName?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let client = clientName(for: caller) else {
            guard let connection, !connection.isEmpty else {
                return String(localized: "Review this before it runs.")
            }
            return String(format: String(localized: "Runs on “%@”."), connection)
        }
        guard let connection, !connection.isEmpty else {
            return String(format: String(localized: "%@ wants to run this."), client)
        }
        return String(format: String(localized: "%1$@ wants to run this on “%2$@”."), client, connection)
    }

    internal static var destructiveDataWarning: String {
        String(localized: "This may permanently modify or delete data and cannot be undone.")
    }

    internal static func destructiveWarning(of request: OperationConfirmationRequest) -> String? {
        request.isDestructive ? destructiveDataWarning : nil
    }

    // A rename has no statement to show (two engines rename without SQL), so it stays an alert.
    @MainActor
    internal static func makeAlert(for request: OperationConfirmationRequest) -> NSAlert {
        // A check by eye before a statement runs: nothing takes Return, and a destructive one is red.
        AlertHelper.makeAlert(AlertContent(
            title: request.operationDescription,
            message: [subtitle(of: request), destructiveWarning(of: request)]
                .compactMap { $0 }
                .joined(separator: "\n\n"),
            kind: .approval(allow: confirmTitle, decline: String(localized: "Cancel"), allowIsDestructive: request.isDestructive),
            style: request.isDestructive ? .critical : .warning
        ))
    }

    private static func clientName(for caller: OperationCaller) -> String? {
        switch caller {
        case .userInterface, .importPipeline, .backgroundMaintenance:
            return nil
        case .mcpClient(let label):
            return label ?? String(localized: "An MCP client")
        case .aiAssistant:
            return String(localized: "The AI assistant")
        case .appleScript(let client):
            return client ?? String(localized: "Another app")
        case .shortcuts:
            return String(localized: "Shortcuts")
        }
    }
}

internal struct AlertOperationConfirming: OperationConfirming {
    @MainActor
    func confirm(_ request: OperationConfirmationRequest) async -> Bool {
        let window = WindowLifecycleMonitor.shared.activeWindow(
            for: request.connectionId,
            preferring: NSApp.keyWindow
        ).map(Self.frontmostSheet(of:))

        guard !Task.isCancelled else { return false }
        let statements = OperationConfirmationPrompt.statements(of: request)
        guard !statements.isEmpty else {
            let alert = OperationConfirmationPrompt.makeAlert(for: request)
            let withdrawal = AlertWithdrawal(alert)
            // A caller that gives up (a debug run stopped while it waits) takes the alert down as Cancel.
            return await withTaskCancellationHandler {
                await AlertHelper.response(to: alert, in: window) == .alertFirstButtonReturn
            } onCancel: {
                withdrawal.withdraw()
            }
        }

        return await AlertHelper.runStatementConfirmation(
            title: request.operationDescription,
            subtitle: OperationConfirmationPrompt.subtitle(of: request),
            warning: OperationConfirmationPrompt.destructiveWarning(of: request),
            statements: statements,
            databaseType: request.databaseType,
            confirmTitle: OperationConfirmationPrompt.confirmTitle,
            isDestructive: request.isDestructive,
            window: window
        )
    }

    // A run started from a sheet asks on that sheet: an alert on the window would queue behind a sheet waiting on it.
    // An alert or a decision still waiting for its own answer is never the parent.
    internal static func frontmostSheet(of window: NSWindow) -> NSWindow {
        var frontmost = window
        while let sheet = frontmost.attachedSheet, !(sheet is NSPanel), !(sheet is ModalDecisionWindow) {
            frontmost = sheet
        }
        return frontmost
    }
}

// Lets a cancellation, which can arrive on any thread, answer an alert on the main actor.
private final class AlertWithdrawal: @unchecked Sendable {
    private weak var alert: NSAlert?

    init(_ alert: NSAlert) {
        self.alert = alert
    }

    func withdraw() {
        Task { @MainActor [weak alert] in
            guard let alert else { return }
            if let parent = alert.window.sheetParent {
                parent.endSheet(alert.window, returnCode: .cancel)
            } else if NSApp.modalWindow === alert.window {
                NSApp.stopModal(withCode: .cancel)
            }
        }
    }
}
