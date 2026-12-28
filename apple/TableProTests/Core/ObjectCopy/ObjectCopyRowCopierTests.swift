//
//  ObjectCopyRowCopierTests.swift
//  TableProTests
//
//  The streaming write. Two things decide whether a copy is correct rather than
//  merely finished: the batch never exceeds the engine's bind-parameter
//  ceiling, and the parameters arrive in the order the placeholders expect.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class CopyDriver: PluginDriverStub, @unchecked Sendable {
    var streamed: [[PluginCellValue]] = []
    var batchSize = 2
    var executedQueries: [String] = []
    var executedParameters: [[PluginCellValue]] = []
    var executedTypeNames: [[String?]?] = []
    var quote: (String) -> String = { "`\($0)`" }
    var declaredParameterStyle: ParameterStyle = .questionMark
    var transactionEvents: [String] = []
    var typedLiterals = false

    func literal(for value: PluginCellValue, valueType: String) -> String? {
        guard typedLiterals, let text = value.asText else { return nil }
        return "TYPED('\(text)', \(valueType))"
    }

    // The INSERTs it takes before refusing the rest; nil takes every one.
    var acceptedStatements: Int?

    var parameterStyle: ParameterStyle { declaredParameterStyle }

    func execute(query: String) async throws -> PluginQueryResult {
        executedQueries.append(query)
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        if let acceptedStatements, executedParameters.count >= acceptedStatements {
            throw DatabaseError.queryFailed("The target refused the INSERT")
        }
        executedQueries.append(query)
        executedParameters.append(parameters)
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        executedTypeNames.append(context.parameterTypeNames)
        return try await executeParameterized(query: query, parameters: parameters)
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let rows = streamed
        let size = batchSize
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id", "name"], columnTypeNames: [])))
            var index = 0
            while index < rows.count {
                let end = min(index + size, rows.count)
                continuation.yield(.rows(Array(rows[index..<end])))
                index = end
            }
            continuation.finish()
        }
    }

    var streamContexts: [PluginStatementContext] = []

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamContexts.append(context)
        return streamRows(query: query)
    }

    func quoteIdentifier(_ name: String) -> String { quote(name) }

    func beginTransaction() async throws { transactionEvents.append("begin") }
    func commitTransaction() async throws { transactionEvents.append("commit") }
    func rollbackTransaction() async throws { transactionEvents.append("rollback") }
}

struct ObjectCopyRowCopierTests {
    private func step(
        columns: [String] = ["id", "name"],
        columnTypeNames: [String: String] = [:],
        schema: String? = "public",
        coercer: CrossEngineValueCoercer? = nil,
        serverSideInsert: SyncStatement? = nil,
        estimatedRows: Int? = nil,
        valueTypeColumns: [Int] = []
    ) -> ObjectCopyTableStep {
        ObjectCopyTableStep(
            selection: ObjectCopySelection(kind: .table, name: "orders", schema: schema),
            dropStatements: [],
            sequenceStatements: [],
            createStatements: [],
            truncateStatements: [],
            columns: columns,
            targetColumnTypeNames: columnTypeNames,
            primaryKeyColumns: ["id"],
            sourceQuery: "SELECT `id`, `name` FROM `public`.`orders`",
            valueTypeColumns: valueTypeColumns,
            targetTable: "orders",
            targetSchema: schema,
            estimatedRows: estimatedRows,
            copiesData: true,
            copiesIdentityColumn: false,
            coercer: coercer,
            serverSideInsert: serverSideInsert,
            note: nil
        )
    }

    private func rows(_ count: Int) -> [[PluginCellValue]] {
        (0..<count).map { [.text(String($0)), .text("row\($0)")] }
    }

    @Test
    func everyRowReachesTheTarget() async throws {
        let source = CopyDriver()
        source.streamed = rows(5)
        let target = CopyDriver()

        let outcome = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(outcome.inserted == 5)
        #expect(!outcome.cancelled)
        #expect(target.executedParameters.flatMap { $0 }.count == 10)
    }

    @Test("A value read with its type is written as that type, and one without is bound to its column's")
    func valueTypesReachTheInsert() async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("10"), .text("int")], [.text("2"), .null, .null]]
        let target = CopyDriver()
        target.typedLiterals = true

        let outcome = try await ObjectCopyRowCopier(
            step: step(columnTypeNames: ["id": "int", "name": "sql_variant"], valueTypeColumns: [1]),
            sourceDatabaseType: .mssql, targetDatabaseType: .mssql
        ).copy(from: source, to: target) { _ in }

        #expect(outcome.inserted == 2)
        #expect(target.executedQueries.last?.hasSuffix("VALUES (?, TYPED('10', int)), (?, ?)") == true)
        #expect(target.executedParameters == [[.text("1"), .text("2"), .null]])
        #expect(target.executedTypeNames == [["int", "int", "sql_variant"]])
    }

    @Test("A copy writes U+FFFD as read and counts it only for a SQL Server source", arguments: [DatabaseType.mssql, .mysql])
    func unreadableTextIsCounted(sourceType: DatabaseType) async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("a\u{FFFD}b")], [.text("2"), .text("plain")], [.text("3"), .text("\u{FFFD}")]]
        let target = CopyDriver()

        let outcome = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: sourceType, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(outcome.inserted == 3)
        #expect(target.executedParameters.flatMap { $0 }.contains(.text("a\u{FFFD}b")))
        #expect(outcome.unreadableValues == (sourceType == .mssql ? 2 : 0))
    }

    @Test("A table that fails after a batch was written still carries that batch's count of unreadable values")
    func aPartialFailureKeepsTheCount() async throws {
        let source = CopyDriver()
        // 1,000 rows fill the first INSERT, so the last row goes into a second one.
        source.streamed = [[.text("a"), .text("a\u{FFFD}b")], [.text("b"), .text("\u{FFFD}")]] + rows(999)
        let target = CopyDriver()
        target.acceptedStatements = 1

        do {
            _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mssql, targetDatabaseType: .mysql)
                .copy(from: source, to: target) { _ in }
            Issue.record("The refused second INSERT must fail the table")
        } catch let failure as ObjectCopyRowCopier.PartialFailure {
            #expect(failure.written == 1_000)
            #expect(failure.unreadableValues == 2)
        }
    }

    // A source session holding a transaction runs the copy's SELECT in it at Read-Only, which needs the call check.
    @Test
    func aReadOnlySourceReadSaysItCallsNoUnlistedFunction() async throws {
        let source = CopyDriver()
        source.streamed = rows(1)

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: CopyDriver(), readContext: PluginStatementContext(enforcesReadOnly: true)) { _ in }

        #expect(source.streamContexts.map { $0.enforcesReadOnly } == [true])
        #expect(source.streamContexts.map { $0.callsUnlistedFunction } == [false])
    }

    // One multi-row INSERT per batch, not one per row: that is the whole reason the copy is
    // faster than exporting to a file and importing it back.
    @Test
    func rowsAreWrittenInBatchesRatherThanOneAtATime() async throws {
        let source = CopyDriver()
        source.streamed = rows(2_500)
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.count == 3, "1,000 rows per statement at the row cap")
        #expect(target.executedQueries.allSatisfy { $0.hasPrefix("INSERT INTO `public`.`orders`") })
    }

    // The generator flattens its rows in row-major order, and the copier hands the same
    // sequence to the driver. If those two ever disagree, values land in the wrong columns.
    @Test
    func parametersArriveInPlaceholderOrder() async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("a")], [.text("2"), .text("b")]]
        source.batchSize = 2
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(target.executedParameters.first?.map(\.sortKey) == ["1", "a", "2", "b"])
    }

    @Test
    func theTargetSchemaIsWrittenIntoTheInsert() async throws {
        let source = CopyDriver()
        source.streamed = rows(1)
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.first == "INSERT INTO `public`.`orders` (`id`, `name`) VALUES (?, ?), (?, ?)".replacingOccurrences(
                of: ", (?, ?)", with: ""
            ))
    }

    @Test
    func anUnqualifiedTargetKeepsThePlainName() async throws {
        let source = CopyDriver()
        source.streamed = rows(1)
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(step: step(schema: nil), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.first == "INSERT INTO `orders` (`id`, `name`) VALUES (?, ?)")
    }

    @Test
    func anEmptyTableWritesNothing() async throws {
        let source = CopyDriver()
        let target = CopyDriver()

        let outcome = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(outcome.inserted == 0)
        #expect(target.executedQueries.isEmpty)
    }

    // A row of the wrong width means the source answered a different question from the one the
    // plan asked, and writing it would put values in the wrong columns.
    @Test
    func aMisalignedRowStopsTheTable() async {
        let source = CopyDriver()
        source.streamed = [[.text("1")]]
        let target = CopyDriver()

        do {
            _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
                .copy(from: source, to: target) { _ in }
            Issue.record("A row of the wrong width must not be written")
        } catch {
            #expect(target.executedQueries.isEmpty)
        }
    }

    @Test
    func progressReportsTheRunningTotal() async throws {
        let source = CopyDriver()
        source.streamed = rows(2_500)
        let target = CopyDriver()
        let reported = Reported()

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { reported.append($0) }

        #expect(reported.values == [1_000, 2_000, 2_500])
    }

    // MARK: - Batch bounds

    // A bind-parameter count is not a size: six rows of 400,000 characters sit well inside the row
    // cap and used to go out as one statement no server would take. The sizing arithmetic itself
    // moved to SQLWriteBatchBudgetTests, onto the type that now owns it.
    @Test
    func aByteHeavyCopyIsSplitAcrossStatements() async throws {
        let source = CopyDriver()
        let wide = String(repeating: "a", count: 400_000)
        source.streamed = (0 ..< 6).map { [.text(String($0)), .text(wide)] }
        source.batchSize = 6
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.count > 1, "one mebibyte holds two of these rows")
        #expect(target.executedParameters.flatMap { $0 }.count == 12)
        for batch in target.executedParameters {
            #expect(SQLWriteBatchBudget(maxRows: 1_000)
                    .byteCount(of: batch.map { PluginCellValue.text($0.asText ?? "") }) <= SQLWriteBatchBudget.maximumBytes + 400_012,
                "no batch may exceed the budget by more than the one row that cannot be split")
        }
    }

    // A row over the budget on its own cannot be split, so it goes out alone rather than being
    // dropped or looping forever.
    @Test
    func aRowOverTheBudgetIsStillWritten() async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text(String(repeating: "a", count: 2_000_000))]]
        source.batchSize = 1
        let target = CopyDriver()

        let outcome = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(outcome.inserted == 1)
        #expect(target.executedQueries.count == 1)
    }

    // MARK: - Crossing engines

    // A `t` from PostgreSQL bound into a MySQL `TINYINT(1)` is 0 outside strict mode, so every
    // `true` in the table would arrive as `false` with nothing reported.
    @Test
    func valuesAreReshapedForTheTarget() async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("t")]]
        let target = CopyDriver()
        let coercer = CrossEngineValueCoercer(
            pairs: [
                .init(source: .integer(bytes: 4), target: .integer(bytes: 4)),
                .init(source: .boolean, target: .boolean)
            ],
            from: .postgres
        )

        _ = try await ObjectCopyRowCopier(
            step: step(columns: ["id", "live"], coercer: coercer),
            sourceDatabaseType: .postgresql,
            targetDatabaseType: .mysql
        ).copy(from: source, to: target) { _ in }

        #expect(target.executedParameters.first?.map(\.sortKey) == ["1", "1"])
    }

    // MARK: - BIT columns

    // Bound as text, MySQL stores the characters' bytes in a BIT column: 5 lands as 53.
    @Test
    func aMySQLBitColumnIsWrittenAsTheNumber() async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("5")]]
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(
            step: step(columns: ["id", "flags"], columnTypeNames: ["id": "int", "flags": "bit(8)"]),
            sourceDatabaseType: .mysql,
            targetDatabaseType: .mysql
        ).copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.first == "INSERT INTO `public`.`orders` (`id`, `flags`) VALUES (?, CAST(? AS UNSIGNED))")
        #expect(target.executedParameters.first?.map(\.sortKey) == ["1", "5"])
    }

    @Test
    func aMySQLTableCopyCarriesItsBitTypes() throws {
        let draft = try Self.draft(
            columns: [
                PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true),
                PluginColumnInfo(name: "flags", dataType: "bit(8)")
            ],
            from: .mysql,
            to: .mysql
        )

        #expect(draft.targetColumnTypeNames["flags"] == "bit(8)")
        #expect(draft.coercer == nil)
    }

    // PostgreSQL reads a bit string as its digits, which MySQL would take as the decimal number 101.
    @Test
    func aPostgresBitStringCopiedToMySQLArrivesAsItsNumber() async throws {
        let draft = try Self.draft(
            columns: [
                PluginColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true),
                PluginColumnInfo(name: "flags", dataType: "bit(8)")
            ],
            from: .postgresql,
            to: .mysql
        )
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("00000101")]]
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(
            step: step(
                columns: draft.targetColumns,
                columnTypeNames: draft.targetColumnTypeNames,
                coercer: draft.coercer
            ),
            sourceDatabaseType: .postgresql,
            targetDatabaseType: .mysql
        ).copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.first?.hasSuffix("VALUES (?, CAST(? AS UNSIGNED))") == true)
        #expect(target.executedParameters.first?.map(\.sortKey) == ["1", "5"])
    }

    @Test
    func aMySQLBitCopiedToPostgresArrivesAsItsDigits() async throws {
        let draft = try Self.draft(
            columns: [
                PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true),
                PluginColumnInfo(name: "flags", dataType: "bit(8)")
            ],
            from: .mysql,
            to: .postgresql
        )
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("5")]]
        let target = CopyDriver()
        target.declaredParameterStyle = .dollar

        _ = try await ObjectCopyRowCopier(
            step: step(
                columns: draft.targetColumns,
                columnTypeNames: draft.targetColumnTypeNames,
                coercer: draft.coercer
            ),
            sourceDatabaseType: .mysql,
            targetDatabaseType: .postgresql
        ).copy(from: source, to: target) { _ in }

        #expect(target.executedQueries.first?.contains("CAST") == false)
        #expect(target.executedParameters.first?.map(\.sortKey) == ["1", "00000101"])
    }

    // MARK: - Column types

    // Oracle stored a copied `00123` in a VARCHAR2 as 123: the driver was never told the column was text.
    @Test
    func eachValueTellsTheTargetItsColumnType() async throws {
        let source = CopyDriver()
        source.streamed = [[.text("1"), .text("00123")], [.text("2"), .text("0.50")]]
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(
            step: step(columnTypeNames: ["id": "NUMBER", "name": "VARCHAR2(20 BYTE)"]),
            sourceDatabaseType: .postgresql,
            targetDatabaseType: .oracle
        ).copy(from: source, to: target) { _ in }

        // Oracle takes one row per INSERT.
        #expect(target.executedTypeNames == [["NUMBER", "VARCHAR2(20 BYTE)"], ["NUMBER", "VARCHAR2(20 BYTE)"]])
        #expect(target.executedParameters.map { row in row.map { $0.sortKey } } == [["1", "00123"], ["2", "0.50"]])
    }

    @Test
    func aTargetOfNoKnownColumnTypesIsToldNone() async throws {
        let source = CopyDriver()
        source.streamed = rows(1)
        let target = CopyDriver()

        _ = try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: target) { _ in }

        #expect(target.executedTypeNames == [nil])
    }

    private static func draft(
        columns: [PluginColumnInfo],
        from source: DatabaseType,
        to target: DatabaseType
    ) throws -> ObjectCopyTableDraft {
        let read = TableStructureRead(
            table: PluginTableInfo(name: "orders", type: "TABLE", schema: nil, comment: nil),
            columns: columns,
            indexes: [],
            foreignKeys: [],
            metadata: nil,
            failure: nil
        )
        return ObjectCopyTableDraft(
            selection: ObjectCopySelection(kind: .table, name: "orders", schema: nil),
            read: read,
            snapshot: try #require(read.snapshot),
            targetSnapshot: nil,
            existsInTarget: false,
            sourceSchema: nil,
            targetSchema: nil,
            targetServerVersion: nil,
            request: ObjectCopyRequest(
                source: endpoint(source),
                destination: .existing(endpoint(target)),
                objects: [],
                content: .structureAndData,
                existingPolicy: .skip
            )
        )
    }

    private static func endpoint(_ type: DatabaseType) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: nil),
            connectionName: type.rawValue,
            databaseType: type,
            safeModeLevel: .silent,
            color: .blue
        )
    }

    // MARK: - The server-side path

    // One statement instead of a stream, and the source driver is never read from at all.
    @Test
    func aServerSideCopyRunsOneStatementAndReadsNothing() async throws {
        let source = CopyDriver()
        source.streamed = rows(5)
        let target = CopyDriver()
        let statement = SyncStatement(
            sql: "INSERT INTO `orders` (`id`) SELECT `id` FROM `shop`.`orders`;",
            objectName: "orders",
            summary: "server side"
        )

        let outcome = try await ObjectCopyRowCopier(
            step: step(serverSideInsert: statement, estimatedRows: 5),
            sourceDatabaseType: .mysql,
            targetDatabaseType: .mysql
        ).copy(from: source, to: target) { _ in }

        #expect(target.executedQueries == [statement.sql])
        #expect(target.executedParameters.isEmpty)
        #expect(!outcome.cancelled)
    }

    // The server's own count and never the plan's estimate. `rowsAffected` cannot tell "the driver
    // reported nothing" from "the statement matched nothing", so standing the estimate in for zero
    // told the user a copy of an empty table had written however many rows a stale table statistic
    // had guessed at.
    @Test
    func theServerCountIsReportedRatherThanTheEstimate() async throws {
        let outcome = try await ObjectCopyRowCopier(
            step: step(
                serverSideInsert: SyncStatement(sql: "INSERT INTO x SELECT 1;", objectName: "x", summary: ""),
                estimatedRows: 42
            ),
            sourceDatabaseType: .mysql,
            targetDatabaseType: .mysql
        ).copy(from: CopyDriver(), to: CopyDriver()) { _ in }

        #expect(outcome.inserted == 0)
    }
}

private final class Reported: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [Int] = []

    func append(_ value: Int) {
        lock.lock()
        storage.append(value)
        lock.unlock()
    }

    var values: [Int] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }
}
