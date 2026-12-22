//
//  PluginDriverError.swift
//  TableProPluginKit
//

import Foundation

public protocol PluginDriverError: LocalizedError, Sendable {
    var pluginErrorMessage: String { get }
    var pluginErrorCode: Int? { get }
    var pluginSqlState: String? { get }
    var pluginErrorDetail: String? { get }
    // A connection field (a toggle) whose being on would have let the statement run, so the host can offer to turn it
    // on and reconnect. Nil for every other failure.
    var enablingConnectionFieldId: String? { get }
    // True when the server ran the statement before the driver reported this failure about it, as Oracle stores a
    // unit with compilation errors. The host then counts the statement as run.
    var statementRanOnServer: Bool { get }
}

public extension PluginDriverError {
    var pluginErrorCode: Int? { nil }
    var pluginSqlState: String? { nil }
    var pluginErrorDetail: String? { nil }
    var enablingConnectionFieldId: String? { nil }
    var statementRanOnServer: Bool { false }

    // A server's own text can end in a caret line under the statement (libpq does), so the SQLSTATE goes on a line of
    // its own there, and a detail the text already carries is not added twice.
    var errorDescription: String? {
        var desc = pluginErrorMessage
        if let code = pluginErrorCode, code != 0 {
            desc = "[\(code)] \(desc)"
        }
        if let state = pluginSqlState {
            desc += pluginErrorMessage.contains("\n") ? "\n(SQLSTATE: \(state))" : " (SQLSTATE: \(state))"
        }
        if let detail = pluginErrorDetail, !detail.isEmpty, !pluginErrorMessage.contains(detail) {
            desc += "\nDetail: \(detail)"
        }
        return desc
    }
}

// A statement Stop ended, after which the server rolled back the transaction it ran in. A driver throws it in place of
// the cancellation, so the host can say what the Stop undid.
public struct PluginStopRolledBackTransaction: PluginDriverError {
    public let pluginErrorCode: Int?

    public init(code: Int? = nil) {
        pluginErrorCode = code
    }

    public var pluginErrorMessage: String {
        String(localized: "The statement was stopped, and the server rolled back the transaction it ran in. Every change since that transaction began is undone.")
    }
}
