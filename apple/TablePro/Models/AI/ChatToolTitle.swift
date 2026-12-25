//
//  ChatToolTitle.swift
//  TablePro
//

import Foundation
import TableProMCP
import TableProSQLGrammar

// A tool card says what the call does; the wire name stays in the card's disclosure and in help.
internal enum ChatToolTitle {
    // What the tool does whatever it is given, for a choice that covers every call to it.
    internal static func title(forTool name: String) -> String {
        title(forTool: name, input: .null)
    }

    internal static func title(forTool name: String, input: JsonValue) -> String {
        let table = stringArgument("table", in: input)
        switch name {
        case "execute_query":
            guard let statement = stringArgument("query", in: input) else { return String(localized: "Run a Query") }
            return title(forStatement: statement)
        case "confirm_destructive_operation":
            guard let statement = stringArgument("query", in: input) else {
                return String(localized: "Run a Destructive Statement")
            }
            return title(forStatement: statement)
        case "describe_table":
            guard let table else { return String(localized: "Describe a Table") }
            return String(format: String(localized: "Describe %@"), table)
        case "get_table_ddl":
            guard let table else { return String(localized: "Read a Table Definition") }
            return String(format: String(localized: "Read the Definition of %@"), table)
        case "list_tables":
            return String(localized: "List Tables")
        case "list_schemas":
            return String(localized: "List Schemas")
        case "list_databases":
            return String(localized: "List Databases")
        case "list_connections":
            return String(localized: "List Connections")
        case "get_connection_status":
            return String(localized: "Check the Connection")
        default:
            return name
        }
    }

    // "Run a Query" titled a DELETE as it did a SELECT; the kind and the first table say what the statement does.
    internal static func title(forStatement statement: String) -> String {
        let kind = ChatStatementKind(statement)
        let defined = kind == .changeStructure ? ChatStatementKind.definedObject(in: statement) : nil
        let table = defined ?? QueryTableReferenceResolver.sqlReferences(in: statement, grammar: .ansi).first?.name
        switch kind {
        case .read:
            guard let table else { return String(localized: "Read Data") }
            return String(format: String(localized: "Read %@"), table)
        case .changeData:
            guard let table else { return String(localized: "Change Data") }
            return String(format: String(localized: "Change Data in %@"), table)
        case .changeStructure:
            guard let table else { return String(localized: "Change the Structure") }
            return String(format: String(localized: "Change the Structure of %@"), table)
        case .changePermissions:
            return String(localized: "Change Permissions")
        case .other:
            return String(localized: "Run a Statement")
        }
    }

    // A call that ran and failed says so: the model's paraphrase alone read as success.
    internal static func status(for state: ToolApprovalState, result: ToolResultBlock? = nil) -> ChatToolStatus? {
        switch state {
        case .pending: return .waiting
        case .denied: return .blocked
        case .rejected: return .rejected
        case .cancelled: return .cancelled
        case .approved: return result?.isError == true ? .failed : nil
        }
    }

    // What went wrong, in the server's or the gate's words; nothing for a call that succeeded or was answered by a person.
    internal static func failure(for state: ToolApprovalState, result: ToolResultBlock?) -> String? {
        let text: String
        switch state {
        case .denied(let reason):
            text = reason
        case .approved:
            guard let result, result.isError else { return nil }
            text = withoutMachinePrefixes(result.content)
        case .pending, .rejected, .cancelled:
            return nil
        }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    // "Error: query_failed: no such column" is how a thrown error reaches the model; the card already says Failed.
    private static func withoutMachinePrefixes(_ content: String) -> String {
        var text = Substring(content)
        if text.hasPrefix(errorPrefix) { text = text.dropFirst(errorPrefix.count) }
        if let colon = text.firstIndex(of: ":"), MCPToolErrorCode(rawValue: String(text[..<colon])) != nil {
            text = text[text.index(after: colon)...]
        }
        return String(text)
    }

    private static let errorPrefix = "Error: "

    private static func stringArgument(_ key: String, in input: JsonValue) -> String? {
        guard case .object(let fields) = input, case .string(let value)? = fields[key] else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}

// Status is a symbol and words, never color alone.
internal enum ChatToolStatus: Equatable, Sendable {
    case waiting
    case blocked
    case rejected
    case cancelled
    case failed

    internal var title: String {
        switch self {
        case .waiting: String(localized: "Waiting for You")
        case .blocked: String(localized: "Blocked")
        case .rejected: String(localized: "Rejected")
        case .cancelled: String(localized: "Cancelled")
        case .failed: String(localized: "Failed")
        }
    }

    internal var systemImage: String {
        switch self {
        case .waiting: "hand.raised"
        case .blocked: "nosign"
        case .rejected: "xmark.circle"
        case .cancelled: "stop.circle"
        case .failed: "exclamationmark.triangle"
        }
    }
}

internal enum ChatStatementKind: Equatable {
    case read
    case changeData
    case changeStructure
    case changePermissions
    case other

    internal init(_ statement: String) {
        let grammar = SQLLexicalGrammar.ansi
        var keyword = QueryClassifier.leadingKeyword(of: statement, grammar: grammar)
        if keyword == "WITH" {
            keyword = Self.verbAfterCommonTableExpressions(in: statement, grammar: grammar) ?? "SELECT"
        }
        switch keyword {
        case "SELECT", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "VALUES", "TABLE":
            self = .read
        case "INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE", "UPSERT", "TRUNCATE":
            self = .changeData
        case "CREATE", "ALTER", "DROP", "RENAME", "COMMENT":
            self = .changeStructure
        case "GRANT", "REVOKE":
            self = .changePermissions
        default:
            self = .other
        }
    }

    // The object a CREATE or DROP names, which the context resolver leaves out: `DROP TABLE IF EXISTS shop.audit_log`.
    internal static func definedObject(in statement: String) -> String? {
        let tokens = QueryTokenScanner.tokens(in: statement, grammar: .ansi)
        guard let start = tokens.firstIndex(where: { objectKinds.contains($0.keyword ?? "") }) else { return nil }
        var name: String?
        var index = start + 1
        while index < tokens.count {
            let token = tokens[index]
            if let keyword = token.keyword, ["IF", "NOT", "EXISTS"].contains(keyword), name == nil {
                index += 1
                continue
            }
            guard let identifier = token.identifier else { break }
            name = identifier
            guard index + 2 < tokens.count, tokens[index + 1].isSymbol(".") else { break }
            index += 2
        }
        return name
    }

    private static let objectKinds: Set<String> = ["TABLE", "VIEW", "INDEX", "SEQUENCE", "FUNCTION", "PROCEDURE", "TRIGGER", "TYPE"]

    // A WITH reads unless its top level writes: `WITH old AS (...) DELETE FROM audit_log ...`.
    private static func verbAfterCommonTableExpressions(in statement: String, grammar: SQLLexicalGrammar) -> String? {
        var depth = 0
        for token in QueryTokenScanner.tokens(in: statement, grammar: grammar) {
            if token.isSymbol("(") { depth += 1; continue }
            if token.isSymbol(")") { depth = max(0, depth - 1); continue }
            guard depth == 0, let keyword = token.keyword else { continue }
            if ["SELECT", "INSERT", "UPDATE", "DELETE", "MERGE"].contains(keyword) { return keyword }
        }
        return nil
    }
}

// A file database is named by its file; the path stays in help.
internal struct ChatToolTargetRow: Equatable, Sendable {
    internal let label: String
    internal let value: String
    internal var help: String?

    internal static func rows(connection: String?, database: String?, schema: String?) -> [ChatToolTargetRow] {
        var rows: [ChatToolTargetRow] = []
        if let connection, !connection.isEmpty {
            rows.append(ChatToolTargetRow(label: String(localized: "Connection"), value: connection))
        }
        if let database, !database.isEmpty {
            if isFilePath(database) {
                let name = URL(fileURLWithPath: (database as NSString).expandingTildeInPath).lastPathComponent
                rows.append(ChatToolTargetRow(label: String(localized: "Database"), value: name, help: database))
            } else {
                rows.append(ChatToolTargetRow(label: String(localized: "Database"), value: database))
            }
        }
        if let schema, !schema.isEmpty {
            rows.append(ChatToolTargetRow(label: String(localized: "Schema"), value: schema))
        }
        return rows
    }

    // The arguments a statement card does not show elsewhere, by their wire names, in key order.
    internal static func argumentRows(_ input: JsonValue) -> [ChatToolTargetRow] {
        guard case .object(let fields) = input else { return [] }
        return fields.keys.sorted().compactMap { key in
            guard !shownElsewhere.contains(key), let value = fields[key].flatMap(scalarText) else { return nil }
            return ChatToolTargetRow(label: key, value: value)
        }
    }

    private static let shownElsewhere: Set<String> = ["query", "database", "schema"]

    // A nested value is shown as compact JSON, so the card hides nothing the tool will receive.
    private static func scalarText(_ value: JsonValue) -> String? {
        switch value {
        case .string(let text): return text
        case .int(let number): return String(number)
        case .double(let number): return String(number)
        case .bool(let flag): return flag ? "true" : "false"
        case .null: return "null"
        case .array, .object:
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
            return (try? encoder.encode(value)).flatMap { String(data: $0, encoding: .utf8) }
        }
    }

    private static func isFilePath(_ value: String) -> Bool {
        value.hasPrefix("/") || value.hasPrefix("~/") || value.hasPrefix("file:")
    }
}
