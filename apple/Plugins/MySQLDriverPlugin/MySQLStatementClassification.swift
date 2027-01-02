//
//  MySQLStatementClassification.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProMySQLCore
import TableProPluginKit
import TableProSQLGrammar
import TableProSQLVocabulary

internal func mysqlStatementIsReadOnly(_ query: String) -> Bool {
    let keyword = query
        .drop(while: { $0.isWhitespace })
        .prefix(while: { $0.isLetter })
        .uppercased()
    switch keyword {
    case "SELECT", "SHOW", "DESCRIBE", "DESC":
        return true
    default:
        return false
    }
}

// What the driver knows of a statement whose connection was lost under it.
internal enum MySQLStatementOutcome: Equatable, Sendable {
    case neverSent
    case unknown
}

// Reads that write, wait or lock on their own, then reads whose answer belongs to the session that was lost. A fresh
// connection answers `SELECT LAST_INSERT_ID()` with 0 (MySQL 8.4.11), and the `INSERT` before it left the footprint clean.
private let mysqlSideEffectingMarkers: [String] = [
    "NEXTVAL", "SETVAL", "NEXT VALUE FOR", "PREVIOUS VALUE FOR",
    "GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS",
    "INTO OUTFILE", "INTO DUMPFILE",
    "FOR UPDATE", "FOR SHARE", "LOCK IN SHARE MODE",
    "UUID_SHORT", "MASTER_POS_WAIT", "SOURCE_POS_WAIT",
    "BENCHMARK", "SLEEP",
    "LAST_INSERT_ID", "ROW_COUNT", "FOUND_ROWS", "CONNECTION_ID",
    "@IDENTITY", "SESSION.IDENTITY", "LOCAL.IDENTITY",
    "SHOW WARNINGS", "SHOW ERRORS", "SHOW COUNT", "WARNING_COUNT", "@ERROR_COUNT", "SESSION.ERROR_COUNT", "LOCAL.ERROR_COUNT",
    "SHOW STATUS", "SHOW SESSION STATUS", "SHOW LOCAL STATUS", "SESSION_STATUS",
]

// `'app'@'%'` in these names an account, and neither takes a user variable.
private let mysqlAccountReads = ["SHOW GRANTS", "SHOW CREATE USER"]

// The replacement session has lost every variable, `USE` and `sql_mode` the first one held, and answers without raising
// (measured on MySQL 8.4.11: `SELECT @probe` came back NULL over 42), so only a session holding nothing may replay.
internal func mysqlMayReplay(
    _ query: String,
    on footprint: MySQLSessionFootprint,
    after outcome: MySQLStatementOutcome = .unknown,
    flavor: MySQLServerFlavor = .mysql,
    comments: MySQLCommentRules? = .mySQL,
    banner: String? = nil
) -> Bool {
    footprint.isClean
        && (outcome == .neverSent || mysqlReplayCannotWrite(banner: banner, flavor: flavor))
        && mysqlStatementIsSafeToReplay(query, after: outcome, flavor: flavor, comments: comments)
}

// A view can call a function its statement does not show, and only a read-only transaction keeps that one from writing.
internal func mysqlReplayCannotWrite(banner: String?, flavor: MySQLServerFlavor) -> Bool {
    !SQLReadOnlyFunctionCalls.queryFunctionsCanWrite.contains(flavor.databaseTypeId)
        || MySQLReadOnlyTransaction.isAvailable(banner: banner, flavor: flavor)
}

internal let mysqlConnectionLossCodes: Set<UInt32> = [2_006, 2_013, 2_055]

// Two losses that reach an open session under another code. Over TLS a closed or silent socket reads as
// CR_SSL_CONNECTION_ERROR, and MySQL 8.0.24 answers one statement on a session it closed for being idle with
// ER_CLIENT_INTERACTION_TIMEOUT, having run nothing (measured on MySQL 8.4 and MariaDB 11.4).
internal func mysqlFailureOnOpenSession(_ failure: MySQLStatementFailure, flavor: MySQLServerFlavor) -> MySQLStatementFailure {
    switch failure.code {
    case 2_026:
        MySQLStatementFailure(code: 2_013, message: "Lost connection to server during query (\(failure.message))")
    // MariaDB numbers its own errors from 4000, and OceanBase sends its internal codes there.
    case 4_031 where flavor == .mysql:
        MySQLStatementFailure(code: 2_006, message: failure.message)
    default:
        failure
    }
}

/// libmariadb's own errors, `CR_MIN_ERROR` to `CR_MAX_ERROR`. The server never sends one.
internal let mysqlClientErrorCodes: ClosedRange<UInt32> = 2_000...2_999

/// Whether a failed statement leaves the connection's transaction flag in doubt, so the server should be asked again.
///
/// An ERR packet carries no status flags, so after a failure the flag is still the last OK's. A failed `CREATE TABLE`
/// inside a transaction has already committed it (`scripts/probes/check-mysql-dump-session.sh`, step f), and the
/// flag goes on saying it is open. Only the server's own refusal counts: a client error leaves the session itself in
/// doubt, and code 0 is the driver's own error, which never reached the server.
internal func mysqlTransactionFlagMayBeStale(afterFailureCode code: UInt32, isFlagOpen: Bool, hasStatusFlags: Bool) -> Bool {
    guard hasStatusFlags, isFlagOpen, code != 0 else { return false }
    return !mysqlClientErrorCodes.contains(code)
}

/// Whether a lost connection may be retaken and the statement run again on the session that
/// replaces it.
///
/// `ma_net_safe_read` reports the client's own read timeout with `CR_SERVER_LOST` (2013), the same
/// code and the same text as a server-side drop, so a statement that waited out the socket timeout
/// is indistinguishable from one the server hung up on. It is not gone: measured on MySQL 5.5.62
/// with a one second query timeout, the server was still running two copies of the statement after
/// the driver reported the connection lost. Replaying adds a third.
internal func mysqlConnectionLossMayReplay(code: UInt32, outlastedSocketTimeout: Bool) -> Bool {
    !outlastedSocketTimeout && mysqlConnectionLossCodes.contains(code)
}

internal func mysqlStatementIsSafeToReplay(
    _ query: String,
    after outcome: MySQLStatementOutcome = .unknown,
    flavor: MySQLServerFlavor = .mysql,
    comments: MySQLCommentRules? = .mySQL
) -> Bool {
    guard mysqlStatementIsReadOnly(query) else { return false }
    let readings = mysqlReadings(flavor: flavor, comments: comments)
    guard let lexings = readings.lexings(of: query) else { return false }
    let statements = lexings.lazy.flatMap { lexing in
        SQLStatementClassifier.statements(of: lexing.text, grammar: lexing.grammar)
            .map { SQLLexing(grammar: lexing.grammar, text: $0) }
    }
    guard statements.allSatisfy({ mysqlReadsWithoutMarker($0, flavor: flavor) }) else { return false }
    guard outcome == .unknown else { return true }

    guard !mysqlCallsUnlistedFunction(query, flavor: flavor, comments: comments) else { return false }
    return statements.allSatisfy { statement in
        switch SQLExplainStatement.read(statement.text, grammar: statement.grammar)?.reading {
        case .describesObject, nil:
            return true
        case .unreadable:
            return false
        // MySQL can call a function in a derived table while it plans, so a plain DESC is held to the same calls.
        case .explains(let start, let runs):
            let explained = (statement.text as NSString).substring(from: start)
            let isRead = mysqlStatementIsReadOnly(mysqlCodeAndNames(of: explained, grammar: statement.grammar))
            return (isRead || !runs) && !mysqlCallsUnlistedFunction(explained, flavor: flavor, comments: comments)
        }
    }
}

private func mysqlReadings(flavor: MySQLServerFlavor, comments: MySQLCommentRules?) -> SQLLexicalReadings {
    SQLLexicalReadings.resolve(
        databaseTypeId: flavor.databaseTypeId,
        declared: nil,
        session: comments.map {
            SQLSessionLexicalFacts(
                determined: SQLLexicalGrammar(rawValue: UInt64(MySQLCommentRules.facts.rawValue)),
                enabled: SQLLexicalGrammar(rawValue: UInt64($0.features.rawValue))
            )
        }
    )
}

private func mysqlCallsUnlistedFunction(
    _ sql: String,
    flavor: MySQLServerFlavor,
    comments: MySQLCommentRules?
) -> Bool {
    let engine = flavor.databaseTypeId
    return SQLReadOnlyFunctionCalls.queryFunctionsCanWrite.contains(engine) && SQLReadOnlyFunctionCalls.callsUnlistedFunction(
        sql,
        databaseTypeId: engine,
        readings: mysqlReadings(flavor: flavor, comments: comments),
        typeNames: SQLEngineVocabulary.mySQL.dataTypes
    )
}

// Whether the server may be told to stop a statement whose rows passed the cap. A kill also ends what the statement has
// left to do: the rest of a `CALL`, or a write that answers with `RETURNING`. Those rows are read and dropped instead.
internal func mysqlMayStopAtRowCap(
    _ query: String,
    flavor: MySQLServerFlavor,
    comments: MySQLCommentRules? = .mySQL
) -> Bool {
    let opened = String(query.drop { $0 == "(" || $0.isWhitespace })
    switch mysqlLeadingKeyword(opened) {
    case "SELECT", "WITH", "TABLE", "VALUES", "SHOW", "DESCRIBE", "DESC", "EXPLAIN":
        return !mysqlCallsUnlistedFunction(query, flavor: flavor, comments: comments)
    default:
        return false
    }
}

private func mysqlReadsWithoutMarker(_ statement: SQLLexing, flavor: MySQLServerFlavor) -> Bool {
    let code = mysqlCodeAndNames(of: statement.text, grammar: statement.grammar)
    guard mysqlStatementIsReadOnly(code) else { return false }
    let collapsed = code
        .uppercased()
        .replacingOccurrences(of: "`", with: "", options: .literal)
        .components(separatedBy: .whitespacesAndNewlines)
        .filter { !$0.isEmpty }
        .joined(separator: " ")
    guard !mysqlSideEffectingMarkers.contains(where: { collapsed.contains($0) }) else { return false }
    // Databend spells a stage `@name` and has no user variable.
    return flavor.isDatabend
        || mysqlAccountReads.contains { collapsed.hasPrefix($0) }
        || !MySQLUserVariables(in: statement.text).isNamed
}

// Comments and string literals are blanked. A quoted name stays: `LAST_INSERT_ID`() calls the function, and so does
// "LAST_INSERT_ID"() under ANSI_QUOTES.
private func mysqlCodeAndNames(of statement: String, grammar: SQLLexicalGrammar) -> String {
    let source = statement as NSString
    let code = SQLCodeProjection.code(of: statement, grammar: grammar) as NSString
    let kept = NSMutableString(string: code)
    var index = 0
    while index < source.length {
        guard let span = SQLNonCodeSpan.span(at: index, in: source, grammar: grammar) else {
            index += 1
            continue
        }
        if span.kind == .quoted,
           source.character(at: span.start) == SqlLexer.backtick || mysqlOpensCall(after: span.end, in: code) {
            let range = NSRange(location: span.start, length: span.end - span.start)
            kept.replaceCharacters(in: range, with: source.substring(with: range))
        }
        index = max(span.end, index + 1)
    }
    return kept as String
}

private func mysqlOpensCall(after end: Int, in code: NSString) -> Bool {
    var index = end
    while index < code.length, SQLFunctionCallScanner.isBlank(code.character(at: index)) {
        index += 1
    }
    return index < code.length && code.character(at: index) == SQLFunctionCallScanner.openParenthesis
}
