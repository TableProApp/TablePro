//
//  QueryFailure.swift
//  TablePro
//

import Foundation
import TableProUIModels

// A failed statement's text as a reader takes it: the server's primary line, the kind of failure, and the rest (the
// statement line and caret, DETAIL, HINT, SQLSTATE) kept for Show Details, where a fixed-width font lines the caret up.
struct QueryFailure: Equatable {
    enum Kind: Equatable {
        case syntax
        case unknownName
        case constraint
        case permission
        case connectionLost
        case other
    }

    let primary: String
    let details: String?
    let sqlState: String?
    let kind: Kind

    init(message: String) {
        var text = message.trimmingCharacters(in: .whitespacesAndNewlines)
        var extras: [String] = []

        var state: String?
        if let match = text.range(of: #"\(SQLSTATE: ([0-9A-Z]{5})\)"#, options: .regularExpression) {
            state = String(text[match].dropFirst("(SQLSTATE: ".count).dropLast())
            text.removeSubrange(match)
        }
        if let match = text.range(of: #"^\[-?[0-9]+\] "#, options: .regularExpression) {
            let code = text[match].trimmingCharacters(in: CharacterSet(charactersIn: "[] "))
            extras.append(String(format: String(localized: "Error code: %@"), code))
            text.removeSubrange(match)
        }

        let lines = text.components(separatedBy: "\n")
            .map { $0.trimmingCharacters(in: CharacterSet(charactersIn: "\r")) }
        let first = lines.firstIndex { !$0.trimmingCharacters(in: .whitespaces).isEmpty } ?? 0
        let primary = Self.withoutSeverity(lines.indices.contains(first) ? lines[first] : text)
            .trimmingCharacters(in: .whitespaces)
        let rest = lines.dropFirst(first + 1)
            .filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        if let state { extras.append("SQLSTATE: \(state)") }

        let details = (Array(rest) + extras).joined(separator: "\n")
        self.primary = primary.isEmpty ? message : primary
        self.details = details.isEmpty ? nil : details
        self.sqlState = state
        self.kind = Self.kind(sqlState: state, text: primary.lowercased())
    }

    // Fix with AI helps with the statement's own text, never an outage, a refusal or the data's rules. Past the kinds it
    // names, SQLSTATE class 42 is the statement's (a missing GROUP BY, a type mismatch), and an engine that sends no
    // SQLSTATE has had its outages and refusals named by their words already.
    var isStatementError: Bool {
        switch kind {
        case .syntax, .unknownName: true
        case .other: sqlState.map { $0.hasPrefix("42") } ?? true
        case .constraint, .permission, .connectionLost: false
        }
    }

    var title: String {
        switch kind {
        case .syntax: String(localized: "Syntax Error")
        case .unknownName: String(localized: "Unknown Table or Column")
        case .constraint: String(localized: "Constraint Violated")
        case .permission: String(localized: "Permission Denied")
        case .connectionLost: String(localized: "Connection Lost")
        case .other: String(localized: "Couldn't Run the Statement")
        }
    }

    var symbolName: String {
        switch kind {
        case .connectionLost: "bolt.horizontal.circle"
        case .permission: "lock"
        default: "exclamationmark.triangle"
        }
    }

    // Show Details carries the whole diagnostic, the first line too, so Copy Details copies what the server said. A
    // one-line error has no details: `ErrorPresentation` drops text that repeats the message.
    var presentation: ErrorPresentation {
        ErrorPresentation(title: title, message: primary, details: ([primary] + [details].compactMap { $0 }).joined(separator: "\n"))
    }

    private static func withoutSeverity(_ line: String) -> String {
        for prefix in ["ERROR:", "FATAL:", "PANIC:"] where line.hasPrefix(prefix) {
            return String(line.dropFirst(prefix.count))
        }
        return line
    }

    private static func kind(sqlState: String?, text: String) -> Kind {
        if let state = sqlState {
            if state == "42601" { return .syntax }
            if ["42P01", "42703", "42883", "42704", "42P02", "42S02", "42S22"].contains(state) { return .unknownName }
            if state.hasPrefix("23") { return .constraint }
            if state == "42501" || state.hasPrefix("28") { return .permission }
            if state.hasPrefix("08") || state.hasPrefix("57P") { return .connectionLost }
        }
        let checks: [(Kind, [String])] = [
            (.connectionLost, ["not connected", "server closed the connection", "terminating connection",
                               "connection reset", "connection lost", "gone away", "lost connection"]),
            (.syntax, ["syntax error", "syntax to use near"]),
            (.unknownName, ["no such table", "no such column", "does not exist", "doesn't exist", "unknown column",
                            "unknown table", "invalid object name", "invalid column name"]),
            (.constraint, ["constraint", "violates", "duplicate key", "duplicate entry"]),
            (.permission, ["permission denied", "access denied", "not authorized"]),
        ]
        for (kind, needles) in checks where needles.contains(where: text.contains) {
            return kind
        }
        return .other
    }
}
