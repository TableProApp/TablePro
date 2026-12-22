//
//  ObjectCopyRowCutTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class CappedSourceDriver: PluginDriverStub, @unchecked Sendable {
    let declaredLimit: Int?
    let rowCount: Int

    init(declaredLimit: Int?, rowCount: Int) {
        self.declaredLimit = declaredLimit
        self.rowCount = rowCount
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        var header = PluginStreamHeader(columns: ["id", "name"], columnTypeNames: [])
        header.rowLimit = declaredLimit
        let rows: [PluginRow] = (0 ..< rowCount).map { [.text(String($0)), .text("row\($0)")] }
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(header))
            continuation.yield(.rows(rows))
            continuation.finish()
        }
    }
}

private final class UnreadableTextSourceDriver: PluginDriverStub, @unchecked Sendable {
    // Readable rows after the first three. A MySQL INSERT takes 1,000 rows, so 1,000 of them need a second one.
    let plainRows: Int

    init(plainRows: Int = 0) {
        self.plainRows = plainRows
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let plain: [PluginRow] = (0 ..< plainRows).map { [.text(String($0 + 4)), .text("plain")] }
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id", "name"], columnTypeNames: [])))
            continuation.yield(.rows(
                [[.text("1"), .text("a\u{FFFD}b")], [.text("2"), .text("plain")], [.text("3"), .text("\u{FFFD}")]] + plain
            ))
            continuation.finish()
        }
    }
}

// Takes the first INSERT and refuses every one after it.
private final class RefusingSecondInsertDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var inserts = 0

    var parameterStyle: ParameterStyle { .questionMark }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        let count = lock.withLock {
            inserts += 1
            return inserts
        }
        guard count == 1 else { throw DatabaseError.queryFailed("The target refused the INSERT") }
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }
}

@MainActor
private final class StubCopyProvider: ScopedMetadataProviding {
    private let drivers: [UUID: DatabaseDriver]

    init(drivers: [UUID: DatabaseDriver]) {
        self.drivers = drivers
    }

    func withMetadataDriver<T: Sendable>(
        scope: DatabaseScope,
        workload: MetadataConnectionPool.Workload,
        _ body: @Sendable @escaping (DatabaseDriver) async throws -> T
    ) async throws -> T {
        guard let driver = drivers[scope.connectionId] else { throw DatabaseError.notConnected }
        return try await body(driver)
    }

    func browseScope(for connectionId: UUID) -> DatabaseScope? { nil }
}

private final class WritingTargetDriver: PluginDriverStub, @unchecked Sendable {
    var parameterStyle: ParameterStyle { .questionMark }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }
}

struct ObjectCopyRowCutTests {
    private func step() -> ObjectCopyTableStep {
        ObjectCopyTableStep(
            selection: ObjectCopySelection(kind: .table, name: "orders", schema: "public"),
            dropStatements: [],
            sequenceStatements: [],
            createStatements: [],
            truncateStatements: [],
            columns: ["id", "name"],
            targetColumnTypeNames: [:],
            primaryKeyColumns: ["id"],
            sourceQuery: "SELECT `id`, `name` FROM `public`.`orders`",
            targetTable: "orders",
            targetSchema: "public",
            estimatedRows: nil,
            copiesData: true,
            copiesIdentityColumn: false,
            coercer: nil,
            serverSideInsert: nil,
            note: nil
        )
    }

    private func copy(from source: CappedSourceDriver) async throws -> ObjectCopyRowCopier.Outcome {
        try await ObjectCopyRowCopier(step: step(), sourceDatabaseType: .mysql, targetDatabaseType: .mysql)
            .copy(from: source, to: WritingTargetDriver()) { _ in }
    }

    // A 6,000,000-row SAP HANA table arrived as 5,000,000 rows and the copy reported success.
    @Test("A copy whose source stream stopped at the driver's limit says where")
    func cutStreamIsReported() async throws {
        let outcome = try await copy(from: CappedSourceDriver(declaredLimit: 3, rowCount: 3))

        #expect(outcome.inserted == 3)
        #expect(outcome.rowCut == 3)
    }

    @Test("A copy that read fewer rows than the driver's limit is whole")
    func shortStreamIsWhole() async throws {
        let outcome = try await copy(from: CappedSourceDriver(declaredLimit: 10, rowCount: 3))

        #expect(outcome.inserted == 3)
        #expect(outcome.rowCut == nil)
    }

    @Test("A cut table's outcome carries the export's wording")
    func cutOutcomeCarriesTheWarning() {
        let selection = ObjectCopySelection(kind: .table, name: "orders", schema: "public")
        let result = ObjectCopyRunResult(
            outcomes: [
                ObjectCopyObjectOutcome(
                    selection: selection,
                    rowsCopied: 3,
                    error: nil,
                    warnings: [StreamRowCutWarning.text(table: selection.qualifiedName, limit: 3)]
                )
            ],
            rowsCopied: 3,
            cancelled: false,
            createdDatabase: nil
        )

        #expect(result.warnings == [StreamRowCutWarning.text(table: selection.qualifiedName, limit: 3)])
        #expect(result.failedCount == 0)
    }

    @MainActor
    @Test("A table copied from SQL Server says how many values hold unreadable text", arguments: [DatabaseType.mssql, .mysql])
    func unreadableTextIsWarned(sourceType: DatabaseType) async throws {
        let result = try await runCopy(
            from: UnreadableTextSourceDriver(), sourceType, into: WritingTargetDriver(), errorHandling: .stopAndRollback
        )

        #expect(result.rowsCopied == 3)
        let expected = sourceType == .mssql ? [UnreadableTextTally.warning(count: 2, table: step().selection.qualifiedName)] : []
        #expect(result.warnings == expected)
    }

    // Stop and commit keeps the first INSERT's rows; Stop and roll back takes them back with the transaction.
    @MainActor
    @Test("A table that fails after writing unreadable text warns while its rows stay, and not once they roll back",
          arguments: [ImportErrorHandling.stopAndCommit, .stopAndRollback])
    func aFailedTableWarnsOnlyForTheRowsItKeeps(errorHandling: ImportErrorHandling) async throws {
        let result = try await runCopy(
            from: UnreadableTextSourceDriver(plainRows: 1_000), .mssql,
            into: RefusingSecondInsertDriver(),
            errorHandling: errorHandling
        )

        let keeps = errorHandling == .stopAndCommit
        #expect(result.failedCount == 1)
        #expect(result.rowsCopied == (keeps ? 1_000 : 0))
        #expect(result.warnings == (keeps ? [UnreadableTextTally.warning(count: 2, table: step().selection.qualifiedName)] : []))
    }

    @MainActor
    private func runCopy(
        from sourceDriver: any PluginDatabaseDriver,
        _ sourceType: DatabaseType,
        into targetDriver: any PluginDatabaseDriver,
        errorHandling: ImportErrorHandling
    ) async throws -> ObjectCopyRunResult {
        let source = Self.endpoint(sourceType, database: "shop")
        let target = Self.endpoint(.mysql, database: "staging")
        let provider = StubCopyProvider(drivers: [
            source.connectionId: PluginDriverAdapter(
                connection: TestFixtures.makeConnection(type: sourceType), pluginDriver: sourceDriver
            ),
            target.connectionId: PluginDriverAdapter(
                connection: TestFixtures.makeConnection(type: .mysql), pluginDriver: targetDriver
            )
        ])
        let table = step()
        let plan = ObjectCopyPlan(
            request: ObjectCopyRequest(
                source: source,
                destination: .existing(target),
                objects: [table.selection],
                content: .data,
                existingPolicy: .appendData,
                errorHandling: errorHandling
            ),
            createsDatabase: false,
            tableSteps: [table],
            definitionSteps: []
        )
        return try await ObjectCopyRunner(manager: provider, gate: AlwaysAllowGate())
            .run(plan, progress: ObjectCopyProgress(progress: Progress()))
    }

    private static func endpoint(_ type: DatabaseType, database: String) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: database, schema: nil),
            connectionName: database,
            databaseType: type,
            safeModeLevel: .silent,
            color: .blue
        )
    }
}
