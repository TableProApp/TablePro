//
//  DuckDBPluginError.swift
//  DuckDBDriverPlugin
//

import Foundation
import TableProPluginKit

nonisolated enum DuckDBPluginError: Error {
    case connectionFailed(String)
    case notConnected
    case catalogUnresolved
    case queryFailed(String)
    case unsupportedOperation
    case fileLocked(DuckDBLockConflict)
    case fileMissing(String)
    case shadowsBuiltIns([String])
    // Nil when the database is in memory, which a reopen would empty.
    case hostPathsUnreachable(DuckDBReleaseOutcome?)
}

nonisolated extension DuckDBPluginError: PluginDriverError {
    var pluginErrorMessage: String {
        switch self {
        case .connectionFailed(let msg): return msg
        case .notConnected: return String(localized: "Not connected to database")
        case .catalogUnresolved:
            return String(localized: "The connection has no current DuckDB catalog to read metadata from")
        case .queryFailed(let msg):
            guard DuckDBFileAccess.isRefusal(msg) else { return msg }
            guard let path = DuckDBFileAccess.refusedPath(in: msg) else {
                return String(localized: """
                    This connection keeps SQL from reaching files outside the database. Turn on Allow File Access for \
                    the connection to let it.
                    """)
            }
            return String(
                format: String(localized: """
                    This connection keeps SQL from reaching files outside the database, so DuckDB did not open %@. Turn \
                    on Allow File Access for the connection to let it.
                    """),
                path
            )
        case .unsupportedOperation: return String(localized: "Operation not supported")
        case .fileLocked(let conflict):
            guard let suggestion = conflict.recoverySuggestion else { return conflict.localizedDescription }
            return "\(conflict.localizedDescription) \(suggestion)"
        case .fileMissing(let path):
            return String(
                format: String(localized: "The database file is no longer at %@."),
                path
            )
        case .shadowsBuiltIns(let names):
            return String(
                format: String(localized: """
                    This DuckDB database defines macros named like DuckDB's own functions: %@. TablePro does not open \
                    it, because its own queries would run those macros in their place.
                    """),
                names.joined(separator: ", ")
            )
        case .hostPathsUnreachable(let outcome):
            let reason = outcome?.keptReason ?? String(
                localized: "The database is in memory, and reopening it would empty it. Reconnect, then try again."
            )
            return String(
                format: String(localized: "TablePro reopens this DuckDB database with access to the files you picked, and could not. %@"),
                reason
            )
        }
    }

    var enablingConnectionFieldId: String? {
        guard case .queryFailed(let msg) = self, DuckDBFileAccess.isRefusal(msg) else { return nil }
        return DuckDBFileAccess.fieldId
    }

    // DuckDB's own text, kept under Details.
    var pluginErrorDetail: String? {
        guard case .queryFailed(let msg) = self, DuckDBFileAccess.isRefusal(msg) else { return nil }
        return msg
    }
}
