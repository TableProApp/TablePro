//
//  ChatToolTitle.swift
//  TablePro
//

import Foundation
import TableProMCP

// A tool card says what the call does; the wire name stays in the card's disclosure and in help.
internal enum ChatToolTitle {
    internal static func title(forTool name: String, input: JsonValue) -> String {
        let table = stringArgument("table", in: input)
        switch name {
        case "execute_query":
            return String(localized: "Run a Query")
        case "confirm_destructive_operation":
            return String(localized: "Run a Destructive Statement")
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

    // A call that ran and failed says so: the model's paraphrase alone read as success.
    internal static func status(for state: ToolApprovalState, result: ToolResultBlock? = nil) -> String? {
        switch state {
        case .pending: return String(localized: "Needs Your Approval")
        case .denied: return String(localized: "Blocked")
        case .rejected: return String(localized: "Rejected")
        case .cancelled: return String(localized: "Cancelled")
        case .approved: return result?.isError == true ? String(localized: "Failed") : nil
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
