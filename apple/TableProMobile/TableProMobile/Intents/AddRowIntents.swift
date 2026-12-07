import AppIntents
import Foundation
import TableProModels
import UniformTypeIdentifiers

nonisolated enum SafeModeProofIntentError: Error, CustomLocalizedStringResourceConvertible {
    case notConfirmed
    case noPasscode

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .notConfirmed:
            "TablePro could not confirm it's you, so no rows were added."
        case .noPasscode:
            "This connection's Safe Mode checks it's you before a change, and this device has no passcode."
        }
    }
}

nonisolated protocol RowInsertingIntent: ForegroundContinuableIntent {
    var connection: ConnectionEntity { get }
    var database: DatabaseEntity? { get }
    var table: TableEntity { get }
}

nonisolated extension RowInsertingIntent {
    func insert(rows: [PayloadRow], lock: AppLockState) async throws -> Int {
        try await unlockApp(lock)
        var savedConnection = try loadConnection()
        switch savedConnection.safeModeLevel.writePermission {
        case .blocked:
            throw Self.readOnlyError(savedConnection)
        case .requiresConfirmation:
            let dialog: IntentDialog
            if rows.count == 1 {
                dialog = "Add one row to \(table.name)?"
            } else {
                dialog = "Add \(rows.count) rows to \(table.name)?"
            }
            try await requestConfirmation(
                actionName: .add,
                dialog: dialog
            )
            // Another device can change the level while the confirmation or the proof is up, so each is followed by a
            // fresh read: the proof follows the level after the confirmation, and Read-Only after either refuses.
            savedConnection = try loadConnection()
            if savedConnection.safeModeLevel.asksForProof {
                try await proveOwner(under: savedConnection.safeModeLevel)
                savedConnection = try loadConnection()
            }
            guard !savedConnection.safeModeLevel.blocksWrites else { throw Self.readOnlyError(savedConnection) }
        case .proceed:
            break
        }
        return try await IntentDatabaseSession.with(connection: savedConnection, lock: lock) { session in
            try await session.insertRows(namespace: database?.id, table: table.name, rows: rows)
        }
    }

    private func loadConnection() throws -> DatabaseConnection {
        guard let saved = IntentConnectionLoader.connection(id: connection.id) else {
            throw IntentDataError.connectionNotFound
        }
        return saved
    }

    private static func readOnlyError(_ connection: DatabaseConnection) -> IntentDataError {
        .readOnly(connection.name.isEmpty ? connection.host : connection.name)
    }

    private func unlockApp(_ lock: AppLockState) async throws {
        guard await lock.evaluateLock() else { return }
        let prompt = String(format: String(localized: "Unlock TablePro to add rows to %@."), table.name)
        try await comeToForeground(prompt, orThrow: AppLockedError())
        guard await lock.unlock() else { throw AppLockedError() }
    }

    // Face ID and the passcode prompt only show in the foreground.
    private func proveOwner(under level: SafeModeLevel) async throws {
        let prompt = String(format: String(localized: "Open TablePro to confirm it's you before adding rows to %@."), table.name)
        try await comeToForeground(prompt, orThrow: SafeModeProofIntentError.notConfirmed)
        switch await SafeModeProof.outcome(under: level) {
        case .passed:
            return
        case .refused, .readOnly:
            throw SafeModeProofIntentError.notConfirmed
        case .unavailable:
            throw SafeModeProofIntentError.noPasscode
        }
    }

    private func comeToForeground(_ prompt: String, orThrow failure: some Error) async throws {
        let dialog = IntentDialog(LocalizedStringResource(String.LocalizationValue(prompt)))
        do {
            if #available(iOS 26.0, *) {
                guard systemContext.currentMode.canContinueInForeground else { throw failure }
                try await continueInForeground(dialog)
            } else {
                try await requestToContinueInForeground(dialog)
            }
        } catch {
            throw failure
        }
    }

    func resultDialog(affectedRows: Int) -> IntentDialog {
        if affectedRows == 1 {
            return "Added one row to \(table.name)."
        }
        return "Added \(affectedRows) rows to \(table.name)."
    }
}

struct AddRowToTableIntent: RowInsertingIntent {
    static let title: LocalizedStringResource = "Add Row to Table"
    static let description = IntentDescription(
        "Add one row to a table on a saved connection. Provide the row as a JSON object or a CSV row.",
        categoryName: "Database",
        searchKeywords: ["TablePro", "database", "SQL", "insert", "row", "table"]
    )
    static let openAppWhenRun = false
    @available(iOS 26.0, *)
    static let supportedModes: IntentModes = [.background, .foreground(.dynamic)]
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @Dependency private var lockState: AppLockState

    @Parameter(title: "Connection")
    var connection: ConnectionEntity

    @Parameter(title: "Database or Schema")
    var database: DatabaseEntity?

    @Parameter(title: "Table")
    var table: TableEntity

    @Parameter(title: "Row (JSON or CSV)")
    var data: String

    static var parameterSummary: some ParameterSummary {
        Summary("Add a row to \(\.$table)") {
            \.$connection
            \.$database
            \.$data
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<Int> & ProvidesDialog {
        let rows = try await RowPayload.parseSingle(data: data, file: nil)
        let count = try await insert(rows: rows, lock: lockState)
        return .result(value: count, dialog: resultDialog(affectedRows: count))
    }
}

struct AddRowsToTableIntent: RowInsertingIntent {
    static let title: LocalizedStringResource = "Add Rows to Table"
    static let description = IntentDescription(
        "Add multiple rows to a table on a saved connection. Provide the rows as a JSON array, CSV text, or a file.",
        categoryName: "Database",
        searchKeywords: ["TablePro", "database", "SQL", "insert", "rows", "table", "import"]
    )
    static let openAppWhenRun = false
    @available(iOS 26.0, *)
    static let supportedModes: IntentModes = [.background, .foreground(.dynamic)]
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @Dependency private var lockState: AppLockState

    @Parameter(title: "Connection")
    var connection: ConnectionEntity

    @Parameter(title: "Database or Schema")
    var database: DatabaseEntity?

    @Parameter(title: "Table")
    var table: TableEntity

    @Parameter(title: "Rows (JSON or CSV)")
    var data: String?

    @Parameter(title: "File", supportedContentTypes: [.commaSeparatedText, .json, .plainText, .data])
    var file: IntentFile?

    static var parameterSummary: some ParameterSummary {
        Summary("Add rows to \(\.$table)") {
            \.$connection
            \.$database
            \.$data
            \.$file
        }
    }

    func perform() async throws -> some IntentResult & ReturnsValue<Int> & ProvidesDialog {
        let rows = try await RowPayload.parse(data: data, file: file)
        let count = try await insert(rows: rows, lock: lockState)
        return .result(value: count, dialog: resultDialog(affectedRows: count))
    }
}
