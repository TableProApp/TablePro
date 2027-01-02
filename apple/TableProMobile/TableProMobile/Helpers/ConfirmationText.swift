import Foundation
import TableProModels
import TableProQuery
import TableProSQLGrammar

// What a confirmation says before the app deletes, clears, disconnects or writes. Each names what it acts on.
nonisolated enum ConfirmationText {
    private static let maximumKeyValueLength = 60
    private static let maximumStatementLineLength = 120
    private static let maximumScannedLength = 4_000

    static var cannotBeUndone: String {
        String(localized: "This can't be undone.")
    }

    static func deleteTitle(_ name: String) -> String {
        String(format: String(localized: "Delete “%@”?"), name)
    }

    static func deleteConnectionsTitle(_ names: [String]) -> String {
        names.count > 1
            ? String(format: String(localized: "Delete %d Connections?"), names.count)
            : deleteTitle(names.first ?? "")
    }

    static func deleteGroupMessage(deletesSubgroups: Bool) -> String {
        deletesSubgroups
            ? String(localized: "Its subgroups are deleted too. Their connections move to Ungrouped.")
            : String(localized: "Its connections move to Ungrouped.")
    }

    static func truncateTitle(_ table: String) -> String {
        String(format: String(localized: "Delete All Rows from “%@”?"), table)
    }

    static func dropTitle(_ table: String) -> String {
        String(format: String(localized: "Drop “%@”?"), table)
    }

    static func disconnectTitle(_ connectionName: String) -> String {
        String(format: String(localized: "Disconnect from “%@”?"), connectionName)
    }

    static func clearHistoryTitle(_ connectionName: String) -> String {
        String(format: String(localized: "Clear History for “%@”?"), connectionName)
    }

    static func clearHistoryMessage(deletesDamagedCopy: Bool) -> String {
        guard deletesDamagedCopy else { return cannotBeUndone }
        return String(
            localized: "The damaged history file, which holds queries from every connection, is deleted too. This can't be undone."
        )
    }

    static func deleteRowTitle(table: String) -> String {
        String(format: String(localized: "Delete Row from “%@”?"), table)
    }

    // A dialog's title is drawn as plain text, so `^[…](inflect: true)` would show as typed.
    static func deleteRowsTitle(count: Int, table: String) -> String {
        count == 1
            ? deleteRowTitle(table: table)
            : String.localizedStringWithFormat(String(localized: "Delete %d Rows from “%@”?"), count, table)
    }

    // A table without a key matches a row on every column, so there is no key to name.
    static func deleteRowMessage(key: [(column: String, value: String)]?) -> String {
        guard let key, !key.isEmpty else { return cannotBeUndone }
        let named = key.map { "\($0.column) = \(shortened($0.value))" }.joined(separator: ", ")
        return String(format: String(localized: "The key of this row is %@. This can't be undone."), named)
    }

    static func writeQueryTitle(_ connectionName: String) -> String {
        String(format: String(localized: "Run Write Query on “%@”?"), connectionName)
    }

    // The first statement that writes, not a SELECT that runs before it. The ellipsis says more runs than the line shows.
    static func writeQueryLine(
        of script: QueryScript,
        databaseType: DatabaseType,
        session: SQLSessionLexicalFacts? = nil
    ) -> String {
        let statements = script.units.flatMap { script.statements(in: $0) }
        let write = statements.first {
            SQLWriteClassifier.isWriteQuery($0, databaseType: databaseType, session: session)
        } ?? statements.first
        guard let write else { return "" }
        let shown = code(of: write, databaseType: databaseType)
        let line = SavedQueryPreview.firstLine(of: shown, maximumLength: maximumStatementLineLength) ?? ""
        let showsEverything = statements.count == 1 && script.requestCount == 1 && line == shown
        return showsEverything ? line : "\(line)…"
    }

    // A comment above a statement would be the line shown. The scan is bounded, since a statement can be a whole dump.
    private static func code(of statement: String, databaseType: DatabaseType) -> String {
        let trimmed = statement.trimmingCharacters(in: .whitespacesAndNewlines)
        guard databaseType.speaksSQL else { return trimmed }
        let text = trimmed as NSString
        let code = SQLExpressionFragment.strippingComments(
            text.substring(to: min(text.length, maximumScannedLength)), databaseTypeId: databaseType.rawValue
        )
        return code.isEmpty ? trimmed : code
    }

    private static func shortened(_ value: String) -> String {
        guard let end = value.index(value.startIndex, offsetBy: maximumKeyValueLength, limitedBy: value.endIndex),
              end < value.endIndex else { return value }
        return "\(value[..<end])…"
    }
}
