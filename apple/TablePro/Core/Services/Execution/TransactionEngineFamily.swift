//
//  TransactionEngineFamily.swift
//  TablePro
//
//  Which engines refuse the same statements inside a transaction block.
//
//  Not the same grouping as `SqlDialect`, which exists to lex a script: that one files DuckDB
//  under `.sqlite` because both take its string literals, and SQL Server under `.generic`. Their
//  transaction rules are unrelated. SQLite refuses `VACUUM` and a `PRAGMA journal_mode` inside a
//  transaction and DuckDB allows both, so reusing the lexing grouping would unwrap every DuckDB
//  batch that vacuums and leave every SQL Server batch that backs up wrapped.
//
//  Curated by name, the `SQLTypeFamily` pattern, because what an engine refuses is a fact about
//  that engine and no capability the plugin registry publishes implies it. `DatabaseType` is open,
//  so anything not named here is `.other` and keeps the wrap it has today.
//

import Foundation

internal enum TransactionEngineFamily: String, Hashable, Sendable, CaseIterable {
    case postgres
    case redshift
    case cockroach
    case mysql
    case sqlite
    case duckdb
    case sqlServer
    case oracle
    case redis
    case teradata
    case dameng
    case other

    internal static func of(_ type: DatabaseType) -> TransactionEngineFamily {
        familiesByTypeId[type.rawValue] ?? .other
    }

    /// Whether the app may open a transaction of its own around a batch.
    ///
    /// Redis `MULTI` does not open one so much as start queueing: every command after it answers
    /// `+QUEUED` in place of its own reply and nothing runs until `EXEC`, which then applies the
    /// whole block and puts each command's failure in its own element of one reply array. So a
    /// wrapped batch reports `QUEUED` for every statement, hides every error, and cannot be rolled
    /// back once `EXEC` has run. Measured on Redis 8.10.1: `MULTI; GET s; LPUSH s x; SET t 1; DEL
    /// nokey; INCR s; EXEC` answers five `+QUEUED` and then an array holding two errors, with
    /// `SET t 1` applied.
    internal var wrapsBatchInTransaction: Bool {
        self != .redis
    }

    /// Whether `SAVEPOINT` opens a transaction of its own, which makes a batch holding one a script
    /// that manages its own transaction rather than one running in autocommit. Measured on SQLite
    /// 3.54.0: `SAVEPOINT a; INSERT ...; BEGIN` answers "cannot start a transaction within a
    /// transaction", and on Oracle 23ai `DBMS_TRANSACTION.LOCAL_TRANSACTION_ID` is set after a
    /// `SAVEPOINT` alone. DuckDB has no `SAVEPOINT` at all, and PostgreSQL rejects one outside a
    /// transaction block instead of opening one.
    internal var savepointOpensTransaction: Bool {
        self == .sqlite || self == .oracle
    }

    /// Whether `SET TRANSACTION` opens a transaction, which makes a batch holding one a script that
    /// manages its own. Measured on Oracle 23ai: `DBMS_TRANSACTION.LOCAL_TRANSACTION_ID` is set
    /// right after it, and the transaction lasts until a `COMMIT` or `ROLLBACK`. Oracle has no
    /// `BEGIN` for a transaction, so this is the statement a script opens one with.
    internal var setTransactionOpensTransaction: Bool {
        self == .oracle
    }

    // After a failed statement the block takes nothing but a rollback, so one error costs every pending change.
    internal var failedStatementAbortsTransaction: Bool {
        switch self {
        // Teradata mode rolls back the whole transaction on any failed request, ANSI mode on a failure such as a
        // deadlock; the family cannot see the session's mode, so it takes the stricter one.
        case .postgres, .redshift, .cockroach, .duckdb, .teradata:
            return true
        case .mysql, .sqlite, .sqlServer, .oracle, .redis, .dameng, .other:
            return false
        }
    }

    // Teradata holds a definition statement in a transaction in an ANSI session, and inside one takes nothing after
    // it but COMMIT or ROLLBACK: Error 3722 in ANSI mode, Failure 3932 inside BT, which rolls the whole block back.
    internal var definitionEndsTransaction: Bool {
        self == .teradata
    }

    // A Teradata ANSI session opens a transaction with any request and ends it only with COMMIT or ROLLBACK, so work
    // the app runs without a BEGIN of its own is still pending, and a pooled connection's logoff rolls it back.
    internal var unwrappedWorkStaysOpen: Bool {
        self == .teradata
    }

    // Redshift and DuckDB have no savepoint to take a failed statement back to.
    internal var takesBackAFailedStatement: Bool {
        self == .postgres || self == .cockroach
    }

    private static let familiesByTypeId: [String: TransactionEngineFamily] = [
        "PostgreSQL": .postgres,
        "PGlite": .postgres,
        "AlloyDB": .postgres,
        "Citus": .postgres,
        "Greenplum": .postgres,
        "KingbaseES": .postgres,
        "Redshift": .redshift,
        "CockroachDB": .cockroach,
        "MySQL": .mysql,
        "MariaDB": .mysql,
        "TiDB": .mysql,
        "OceanBase": .mysql,
        "SQLite": .sqlite,
        "libSQL": .sqlite,
        "Turso": .sqlite,
        "DuckDB": .duckdb,
        "SQL Server": .sqlServer,
        "Oracle": .oracle,
        "Redis": .redis,
        "Teradata": .teradata,
        "Dameng": .dameng
    ]
}
