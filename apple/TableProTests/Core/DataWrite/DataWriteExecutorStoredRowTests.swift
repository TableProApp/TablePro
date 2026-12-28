//
//  DataWriteExecutorStoredRowTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// Records every call in order, answers the read of the saved rows, and refuses the calls it is told to.
private final class StoredRowDriver: PluginDriverStub, @unchecked Sendable {
    struct Refusal: Error {}

    static let read = "READ"

    private let refused: Set<String>
    private let affectedRows: Int
    private let stateAfterRead: PluginSessionTransactionState?
    private let engine: String
    private var sessionState: PluginSessionTransactionState
    private(set) var trace: [String] = []

    init(
        refusing refused: Set<String> = [],
        sessionState: PluginSessionTransactionState = .idle,
        affectedRows: Int = 1,
        stateAfterRead: PluginSessionTransactionState? = nil,
        engine: String = "InnoDB"
    ) {
        self.engine = engine
        self.refused = refused
        self.affectedRows = affectedRows
        self.stateAfterRead = stateAfterRead
        self.sessionState = sessionState
    }

    var supportsTransactions: Bool { true }

    func execute(query: String) async throws -> PluginQueryResult {
        let isRead = query.contains("tablepro_key")
        let call = isRead ? Self.read : query
        trace.append(call)
        if isRead, let stateAfterRead { sessionState = stateAfterRead }
        if refused.contains(call) { throw Refusal() }
        return PluginQueryResult(
            columns: isRead ? ["tablepro_key", "id", "price"] : [],
            columnTypeNames: isRead ? ["int4", "int4", "numeric"] : [],
            rows: isRead ? [["0", "1", "12.50"]] : [],
            rowsAffected: affectedRows,
            executionTime: 0
        )
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        PluginTableMetadata(tableName: table, engine: engine)
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    func sessionTransactionState() async -> PluginSessionTransactionState { sessionState }

    func beginTransaction(mode: PluginTransactionAccessMode) async throws {
        trace.append("BEGIN")
        sessionState = .inTransaction
    }

    func commitTransaction() async throws {
        trace.append("COMMIT")
        sessionState = .idle
    }

    func rollbackTransaction() async throws {
        trace.append("ROLLBACK")
        sessionState = .idle
    }
}

@MainActor
struct DataWriteExecutorStoredRowTests {
    private static let update = "UPDATE items SET price = 12.5 WHERE id = 1"
    private static let open = "SAVEPOINT tablepro_stored_rows"
    private static let release = "RELEASE SAVEPOINT tablepro_stored_rows"
    private static let rollBack = "ROLLBACK TO SAVEPOINT tablepro_stored_rows"
    private static let stored: StoredRowValues = [0: [0: "1", 1: "12.50"]]

    private func plan(
        _ databaseType: DatabaseType,
        reading: Bool = true,
        after deletes: [DataWriteStep] = []
    ) throws -> DataWritePlan {
        let operation = RowWriteOperation(
            kind: .update,
            target: DataWriteTarget(database: "shop", schema: nil, table: "items"),
            columns: ["id", "price"],
            primaryKeyColumns: ["id"],
            preImage: ["1", "3.00"],
            postImage: ["1", "12.5"],
            writtenColumns: ["price"],
            refusal: nil
        )
        var plan = DataWritePlan(
            scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: nil),
            databaseType: databaseType,
            steps: deletes + [
                DataWriteStep(
                    kind: .rowWrite, statement: ParameterizedStatement(sql: Self.update, parameters: []),
                    expectedRowCount: 1, rowKind: .update
                ),
            ],
            rowOperations: [operation]
        )
        guard reading else { return plan }
        plan.storedRowRead = try StoredRowRead(
            operations: [operation],
            databaseType: databaseType,
            columnTypeNames: ["id": "integer", "price": "numeric"],
            statements: SQLStatementGenerator(
                tableName: "items", columns: ["id", "price"], primaryKeyColumns: ["id"], databaseType: databaseType,
                quoteIdentifier: { "\"\($0)\"" }
            )
        )
        return plan
    }

    private func adapter(_ driver: StoredRowDriver, _ databaseType: DatabaseType) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: TestFixtures.makeConnection(type: databaseType), pluginDriver: driver)
    }

    @Test("The saved rows are read before COMMIT, while no one else can change them")
    func readsBeforeCommit() async throws {
        let driver = StoredRowDriver()
        let run = try await DataWriteExecutor.run(plan(.sqlite), commitMode: .automatic, on: adapter(driver, .sqlite))

        #expect(driver.trace == ["BEGIN", Self.update, StoredRowDriver.read, "COMMIT"])
        #expect(run.storedRows == Self.stored)
    }

    @Test("A save that keeps nothing for a restore reads nothing")
    func readsNothingUnasked() async throws {
        let driver = StoredRowDriver()
        let run = try await DataWriteExecutor.run(
            plan(.postgresql, reading: false), commitMode: .automatic, on: adapter(driver, .postgresql)
        )

        #expect(driver.trace == ["BEGIN", Self.update, "COMMIT"])
        #expect(run.storedRows.isEmpty)
    }

    @Test("A read that fails still commits the save")
    func failedReadCommits() async throws {
        let driver = StoredRowDriver(refusing: [StoredRowDriver.read])
        let run = try await DataWriteExecutor.run(plan(.sqlite), commitMode: .automatic, on: adapter(driver, .sqlite))

        #expect(driver.trace == ["BEGIN", Self.update, StoredRowDriver.read, "COMMIT"])
        #expect(run.results.count == 1)
        #expect(run.storedRows.isEmpty)
    }

    @Test("PostgreSQL reads inside a savepoint, tried once per connection before anything is written")
    func postgresReadsInsideASavepoint() async throws {
        let driver = StoredRowDriver()
        let connected = adapter(driver, .postgresql)
        let run = try await DataWriteExecutor.run(plan(.postgresql), commitMode: .automatic, on: connected)

        let save = [Self.update, Self.open, StoredRowDriver.read, Self.release, "COMMIT"]
        #expect(driver.trace == ["BEGIN", Self.open, Self.release] + save)
        #expect(run.storedRows == Self.stored)

        _ = try await DataWriteExecutor.run(plan(.postgresql), commitMode: .automatic, on: connected)
        #expect(Array(driver.trace.dropFirst(8)) == ["BEGIN"] + save)
    }

    @Test("A read that fails on PostgreSQL goes back to its savepoint, and the save commits")
    func failedPostgresReadCommits() async throws {
        let driver = StoredRowDriver(refusing: [StoredRowDriver.read])
        let run = try await DataWriteExecutor.run(plan(.postgresql), commitMode: .automatic, on: adapter(driver, .postgresql))

        #expect(Array(driver.trace.suffix(5)) == [Self.update, Self.open, StoredRowDriver.read, Self.rollBack, "COMMIT"])
        #expect(run.storedRows.isEmpty)
    }

    @Test("A PostgreSQL server that refuses savepoints saves in a fresh transaction, and is not asked again")
    func refusedSavepointStillSaves() async throws {
        let driver = StoredRowDriver(refusing: [Self.open])
        let connected = adapter(driver, .postgresql)
        let run = try await DataWriteExecutor.run(plan(.postgresql), commitMode: .automatic, on: connected)

        #expect(driver.trace == ["BEGIN", Self.open, "ROLLBACK", "BEGIN", Self.update, "COMMIT"])
        #expect(run.storedRows.isEmpty)

        _ = try await DataWriteExecutor.run(plan(.postgresql), commitMode: .automatic, on: connected)
        #expect(Array(driver.trace.dropFirst(6)) == ["BEGIN", Self.update, "COMMIT"])
    }

    @Test("DuckDB has no savepoint to protect a read, and SQL Server and Oracle can mask one, so none is read", arguments: [
        DatabaseType.duckdb, .mssql, .oracle,
    ])
    func otherEnginesAreNotRead(databaseType: DatabaseType) async throws {
        let driver = StoredRowDriver()
        let run = try await DataWriteExecutor.run(
            plan(databaseType), commitMode: .automatic, on: adapter(driver, databaseType)
        )

        #expect(driver.trace == ["BEGIN", Self.update, "COMMIT"])
        #expect(run.storedRows.isEmpty)
    }

    @Test("An update that reached no row leaves the record with what was sent")
    func missedUpdateIsNotRead() async throws {
        let driver = StoredRowDriver(affectedRows: 0)
        let delete = DataWriteStep(
            kind: .rowWrite, statement: ParameterizedStatement(sql: "DELETE FROM items WHERE id = 2", parameters: []),
            expectedRowCount: 1, rowKind: .delete
        )
        let run = try await DataWriteExecutor.run(
            plan(.sqlite, after: [delete]), commitMode: .automatic, on: adapter(driver, .sqlite)
        )

        #expect(!driver.trace.contains(StoredRowDriver.read))
        #expect(driver.trace.last == "COMMIT")
        #expect(run.storedRows.isEmpty)
    }

    @Test("A read that could abort the user's own transaction is not sent")
    func usersTransactionIsNotRisked() async throws {
        let driver = StoredRowDriver(sessionState: .inTransaction)
        let run = try await DataWriteExecutor.run(plan(.postgresql), commitMode: .automatic, on: adapter(driver, .postgresql))

        #expect(driver.trace == [Self.update])
        #expect(run.storedRows.isEmpty)
    }

    @Test("A held save whose transaction went during the read is reported as failed")
    func heldSaveReportsALostTransaction() async throws {
        let driver = StoredRowDriver(refusing: [StoredRowDriver.read], stateAfterRead: .idle)

        await #expect(throws: (any Error).self) {
            _ = try await DataWriteExecutor.run(plan(.sqlite), commitMode: .manual, on: adapter(driver, .sqlite))
        }
    }

    @Test("A MyISAM table takes writes at once, so its rows are not read back")
    func myISAMIsNotRead() async throws {
        let driver = StoredRowDriver(engine: "MyISAM")
        let run = try await DataWriteExecutor.run(plan(.mysql), commitMode: .automatic, on: adapter(driver, .mysql))

        #expect(driver.trace == ["BEGIN", Self.update, Self.open, Self.release, "COMMIT"])
        #expect(run.storedRows.isEmpty)
    }

    @Test("A MySQL server that refuses the savepoint still saves")
    func mysqlWithoutSavepointsSaves() async throws {
        let driver = StoredRowDriver(refusing: [Self.open])
        let run = try await DataWriteExecutor.run(plan(.mysql), commitMode: .automatic, on: adapter(driver, .mysql))

        #expect(driver.trace == ["BEGIN", Self.update, Self.open, "COMMIT"])
        #expect(run.storedRows.isEmpty)
    }

    @Test("A MySQL transaction a deadlock took during the read is a failed save, not a silent COMMIT")
    func mysqlLostTransactionFails() async throws {
        let driver = StoredRowDriver(refusing: [StoredRowDriver.read, Self.rollBack], stateAfterRead: .idle)

        await #expect(throws: (any Error).self) {
            _ = try await DataWriteExecutor.run(plan(.mysql), commitMode: .automatic, on: adapter(driver, .mysql))
        }
        #expect(!driver.trace.contains("COMMIT"))
    }

    @Test("A MySQL transaction that outlived a refused rollback to its savepoint is still committed")
    func mysqlLiveTransactionCommits() async throws {
        let driver = StoredRowDriver(refusing: [StoredRowDriver.read, Self.rollBack])
        let run = try await DataWriteExecutor.run(plan(.mysql), commitMode: .automatic, on: adapter(driver, .mysql))

        #expect(Array(driver.trace.suffix(3)) == [Self.rollBack, "SELECT 1", "COMMIT"])
        #expect(run.results.count == 1)
    }
}
