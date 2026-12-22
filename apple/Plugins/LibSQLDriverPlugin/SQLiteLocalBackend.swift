//
//  SQLiteLocalBackend.swift
//  TablePro
//

import CSQLite
import Foundation
import os
import TableProPluginKit
import TableProSQLiteCore

// Where a bounded read stops stepping: at the row past `rowCap`, or at the row whose bytes pass `byteLimit`.
struct LibSQLReadBound: Sendable {
    let rowCap: Int?
    let byteLimit: Int?
}

struct LibSQLLocalFirstStep: Sendable {
    let result: Int32
    let names: [String]
    let typeNames: [String]

    var count: Int32 { Int32(names.count) }
}

protocol LibSQLLocalDatabaseRuntime: Sendable {
    func prepareDatabase(_ db: OpaquePointer, loading extensions: [LoadableExtension]) throws
    func stepFirst(_ statement: OpaquePointer?) -> LibSQLLocalFirstStep
}

struct LibSQLLocalRawResult: Sendable {
    let columns: [String]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    let rowsAffected: Int
    let executionTime: TimeInterval
    let isTruncated: Bool
}

// Its jobs run on a queue of its own, since a statement and a lock wait each block the thread.
actor SQLiteLocalBackend {
    private static let logger = Logger(subsystem: "com.TablePro", category: "SQLiteLocalBackend")

    nonisolated private let executor = SQLiteConnectionExecutor(label: "com.TablePro.libsql.connection")
    nonisolated var unownedExecutor: UnownedSerialExecutor { executor.asUnownedSerialExecutor() }

    private let runtime: any LibSQLLocalDatabaseRuntime
    private var db: OpaquePointer?
    nonisolated private let busyTimeout = LibSQLBusyTimeoutState()

    init(runtime: any LibSQLLocalDatabaseRuntime) {
        self.runtime = runtime
    }

    var isConnected: Bool { db != nil }

    func open(path: String, loading extensions: [LoadableExtension]) throws {
        let result = sqlite3_open(path, &db)

        if result != SQLITE_OK {
            let errorMessage = db.map { String(cString: sqlite3_errmsg($0)) }
                ?? "Unknown SQLite error"
            throw LibSQLError(message: errorMessage)
        }
        guard let db else { throw LibSQLError.notConnected }
        do {
            try runtime.prepareDatabase(db, loading: extensions)
        } catch {
            close()
            throw error
        }
        if !extensions.isEmpty {
            Self.logger.info("Loaded \(extensions.count, privacy: .public) SQLite extension(s)")
        }
        sqlite3_busy_handler(
            db,
            libSQLBusyTimeoutHandler,
            Unmanaged.passUnretained(busyTimeout).toOpaque()
        )
    }

    func close() {
        if db != nil {
            sqlite3_close(db)
            db = nil
        }
    }

    func applyBusyTimeout(_ milliseconds: Int32) {
        busyTimeout.setTimeout(milliseconds: milliseconds)
    }

    nonisolated func cancelBusyWait() {
        busyTimeout.cancel()
    }

    nonisolated var hasRetriedBusyWait: Bool { busyTimeout.hasRetried }

    var dbHandleForInterrupt: Int { db.map { Int(bitPattern: $0) } ?? 0 }

    func executeQuery(_ query: String) throws -> LibSQLLocalRawResult {
        try executeParameterizedQuery(query, parameters: [])
    }

    func executeParameterizedQuery(
        _ query: String,
        parameters: [PluginCellValue]
    ) throws -> LibSQLLocalRawResult {
        guard let db else {
            throw LibSQLError.notConnected
        }
        busyTimeout.beginOperation()

        let startTime = Date()
        let statement = try Self.prepareOnlyStatement(query, db: db)

        defer {
            sqlite3_finalize(statement)
        }

        try bind(parameters, to: statement, db: db)

        let totalChangesBefore = sqlite3_total_changes64(db)
        let firstStep = runtime.stepFirst(statement)
        let columnCount = firstStep.count
        let columns = firstStep.names
        let columnTypeNames = firstStep.typeNames

        var rows: [[PluginCellValue]] = []
        var rowsAffected = 0
        var truncated = false

        var stepResult = firstStep.result
        while stepResult == SQLITE_ROW {
            if rows.count >= PluginRowLimits.emergencyMax {
                truncated = true
                break
            }
            rows.append(rowValues(of: statement, count: columnCount))
            stepResult = sqlite3_step(statement)
        }

        if !truncated {
            try validateCompletion(stepResult, on: db)
        }

        // `sqlite3_changes64` keeps the last write's count, so a statement that wrote nothing would repeat it.
        if columns.isEmpty, sqlite3_total_changes64(db) != totalChangesBefore {
            rowsAffected = Int(sqlite3_changes64(db))
        }

        return LibSQLLocalRawResult(
            columns: columns,
            columnTypeNames: columnTypeNames,
            rows: rows,
            rowsAffected: rowsAffected,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: truncated
        )
    }

    func streamQuery(_ query: String, into spill: PluginRowSpill, bound: LibSQLReadBound? = nil) throws {
        guard let db else {
            throw LibSQLError.notConnected
        }
        busyTimeout.beginOperation()

        let statement = try Self.prepareOnlyStatement(query, db: db)

        defer {
            sqlite3_finalize(statement)
        }

        let firstStep = runtime.stepFirst(statement)
        let columnCount = firstStep.count
        spill.yield(PluginStreamHeader(
            columns: firstStep.names,
            columnTypeNames: firstStep.typeNames,
            estimatedRowCount: nil
        ))

        var batch = PluginRowBatcher()
        var budget = PluginReadBudget(byteLimit: bound?.byteLimit)
        // One row past the cap tells the reader the result was cut.
        let lastRow = bound?.rowCap.flatMap { $0 > 0 ? $0 + 1 : nil } ?? .max
        var rowCount = 0

        var stepResult = firstStep.result
        while stepResult == SQLITE_ROW {
            if Task.isCancelled {
                if !batch.isEmpty {
                    spill.deliver(batch.rows)
                }
                spill.finish(throwing: CancellationError())
                return
            }

            let row = rowValues(of: statement, count: columnCount)
            budget.keep(row)
            rowCount += 1
            let isLast = budget.isSpent || rowCount >= lastRow
            if batch.append(row) || isLast {
                // Synchronous on the actor's thread: an await here would let another call reach the handle mid-statement.
                guard spill.deliver(batch.rows) else { return }
                batch.removeAll()
            }
            // The reader keeps nothing past this row, so the statement is finalized before another step can run.
            if isLast {
                spill.finish()
                return
            }
            stepResult = sqlite3_step(statement)
        }

        if !batch.isEmpty {
            spill.deliver(batch.rows)
        }

        do {
            try validateCompletion(stepResult, on: db)
        } catch {
            spill.finish(throwing: error)
            return
        }
        spill.finish()
    }

    private func validateCompletion(_ stepResult: Int32, on db: OpaquePointer) throws {
        guard stepResult == SQLITE_DONE else {
            if Task.isCancelled || busyTimeout.cancellationRequested {
                throw CancellationError()
            }
            throw LibSQLError(message: String(cString: sqlite3_errmsg(db)))
        }
    }

    private func bind(
        _ parameters: [PluginCellValue],
        to statement: OpaquePointer?,
        db: OpaquePointer
    ) throws {
        guard !parameters.isEmpty else { return }

        let sqliteTransient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

        for (index, param) in parameters.enumerated() {
            let bindIndex = Int32(index + 1)
            let bindResult: Int32

            switch param {
            case .null:
                bindResult = sqlite3_bind_null(statement, bindIndex)
            case .text(let stringValue):
                bindResult = SQLiteText.bind(stringValue, to: statement, at: bindIndex)
            case .bytes(let data):
                bindResult = data.withUnsafeBytes { rawBuffer -> Int32 in
                    let baseAddress = rawBuffer.baseAddress
                    return sqlite3_bind_blob(statement, bindIndex, baseAddress, Int32(data.count), sqliteTransient)
                }
            }

            if bindResult != SQLITE_OK {
                let errorMessage = String(cString: sqlite3_errmsg(db))
                throw LibSQLError(message: "Failed to bind parameter \(index): \(errorMessage)")
            }
        }
    }

    private func rowValues(of statement: OpaquePointer?, count: Int32) -> [PluginCellValue] {
        (0..<count).map { index in
            let colType = sqlite3_column_type(statement, index)
            if colType == SQLITE_NULL {
                return .null
            }
            if colType == SQLITE_BLOB {
                let byteCount = Int(sqlite3_column_bytes(statement, index))
                guard byteCount > 0, let blobPtr = sqlite3_column_blob(statement, index) else {
                    return .bytes(Data())
                }
                return .bytes(Data(bytes: blobPtr, count: byteCount))
            }
            guard let text = SQLiteText.column(statement, index) else {
                return .null
            }
            return .text(text)
        }
    }

    // SQLite compiles only a text's first statement; a second one in the tail would be dropped without a word. The
    // tail is read, never prepared: preparing a PRAGMA already applies it.
    static func prepareOnlyStatement(_ query: String, db: OpaquePointer) throws -> OpaquePointer? {
        try query.withCString { text in
            guard !SQLiteStatementTail.pragmaHoldsSecondStatement(text) else {
                throw LibSQLError(message: String(localized: "Send one statement at a time."))
            }
            var statement: OpaquePointer?
            var tail: UnsafePointer<CChar>?
            guard sqlite3_prepare_v2(db, text, -1, &statement, &tail) == SQLITE_OK else {
                throw LibSQLError(message: String(cString: sqlite3_errmsg(db)))
            }
            guard let tail, SQLiteStatementTail.holdsStatement(tail) else { return statement }
            sqlite3_finalize(statement)
            throw LibSQLError(message: String(localized: "Send one statement at a time."))
        }
    }
}
