//
//  MySQLReadOnlyTransaction+Statement.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProPluginKit

extension MySQLReadOnlyTransaction {
    static let endWithoutChain = "ROLLBACK AND NO CHAIN NO RELEASE"

    // The session state is read on the statement's own queue, so nothing queued behind it can open a transaction first.
    struct Scope: Sendable {
        let reason: Reason
        let runsInOpenTransaction: Bool
        let sessionState: @Sendable (Bool) -> PluginSessionTransactionState
    }

    static var sessionNotIdle: MariaDBPluginError {
        MariaDBPluginError(code: 0, message: notIdleMessage(.externalClients), sqlState: nil)
    }

    static var safeModeSessionNotIdle: MariaDBPluginError {
        MariaDBPluginError(code: 0, message: notIdleMessage(.safeMode), sqlState: nil)
    }

    // An external read stays wrapped on a server too old for the mode, where the begin fails and nothing runs: no host
    // check stands behind it at a writable level. Safe Mode's function check stands behind Read-Only.
    static func reason(for context: PluginStatementContext, flavor: MySQLServerFlavor, banner: String? = nil) -> Reason? {
        guard flavor.enforcesReadOnlyTransactions else { return nil }
        if context.readOnly, context.origin == .external { return .externalClients }
        if context.enforcesReadOnly, isAvailable(banner: banner, flavor: flavor) { return .safeMode }
        return nil
    }

    static func applies(to context: PluginStatementContext, flavor: MySQLServerFlavor) -> Bool {
        reason(for: context, flavor: flavor) != nil
    }

    // `START TRANSACTION` would commit the user's open transaction and release their `LOCK TABLES`, so a session that
    // holds either runs a statement the host checked for unlisted function calls as it is. A `SET autocommit = 0`
    // session holds a transaction from its first statement on.
    static func run<Result>(
        state: PluginSessionTransactionState,
        reason: Reason,
        runsInOpenTransaction: Bool = false,
        send: (String) throws -> Void,
        finish: (() throws -> Void)? = nil,
        statement: () throws -> Result
    ) throws -> Result {
        guard state == .idle else {
            guard runsInOpenTransaction else { throw notIdle(reason) }
            return try statement()
        }
        func close() throws {
            if let finish { try finish() } else { try send(end) }
        }
        do {
            try send(begin)
        } catch {
            try? close()
            throw error
        }
        let result: Result
        do {
            result = try statement()
        } catch {
            try? close()
            throw refusal(from: error, reason: reason)
        }
        try close()
        return result
    }

    static func notIdle(_ reason: Reason) -> MariaDBPluginError {
        switch reason {
        case .externalClients: sessionNotIdle
        case .safeMode: safeModeSessionNotIdle
        }
    }

    // A replay the server refused as a write, or that never went out, says nothing about the statement: it stays lost.
    static func failure(ofReplay error: Error, wasSent: Bool, lost: MariaDBPluginError) -> Error {
        guard let failure = error as? MariaDBPluginError else { return error }
        return wasSent && failure.code != refusalCode ? failure : lost
    }

    static func refusal(from error: Error, reason: Reason) -> Error {
        guard let failure = error as? MariaDBPluginError, failure.code == refusalCode else { return error }
        return MariaDBPluginError(code: failure.code, message: refusalMessage(reason), sqlState: failure.sqlState)
    }
}
