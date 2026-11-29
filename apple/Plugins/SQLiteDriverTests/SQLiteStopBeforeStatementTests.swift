//
//  SQLiteStopBeforeStatementTests.swift
//  SQLiteDriverTests
//

import CSQLite
import Foundation
import TableProPluginKit
import Testing

// Stop cancels the task awaiting a statement, and SQLite's interrupt reaches only a statement already running. A user
// statement that waited for the connection must see the cancellation before it starts. Serialized: two cases add and
// remove the same process-wide SQL function, which SQLite does not count.
@Suite(.serialized)
struct SQLiteStopBeforeStatementTests {
    private let directory: URL

    init() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("sqlite-stop-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    private func connect() async throws -> SQLitePluginDriver {
        let driver = SQLitePluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "",
            database: directory.appendingPathComponent("stop.sqlite").path
        ))
        try await driver.connect()
        return driver
    }

    private static func failure(ofCancelled body: @escaping @Sendable () async throws -> Void) async -> (any Error)? {
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            try await body()
        }
        do {
            try await task.value
            return nil
        } catch {
            return error
        }
    }

    private static func tables(on driver: SQLitePluginDriver) async throws -> [String] {
        try await driver.execute(query: "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .rows.compactMap { $0.first?.asText }
    }

    @Test("A user statement whose task was cancelled runs nothing")
    func cancelledUserStatementRunsNothing() async throws {
        let driver = try await connect()
        defer { driver.disconnect() }

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "CREATE TABLE stopped (a INTEGER)", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }

        #expect(failure is CancellationError)
        #expect(try await Self.tables(on: driver).isEmpty)
    }

    @Test("A parameterized user statement whose task was cancelled runs nothing")
    func cancelledParameterizedStatementRunsNothing() async throws {
        let driver = try await connect()
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "CREATE TABLE kept (a TEXT)")

        let failure = await Self.failure {
            _ = try await driver.executeParameterized(
                query: "INSERT INTO kept VALUES (?)", parameters: [.text("stopped")], context: PluginStatementContext()
            )
        }
        let rows = try await driver.execute(query: "SELECT count(*) FROM kept").rows.first?.first?.asText

        #expect(failure is CancellationError)
        #expect(rows == "0")
    }

    @Test("A user's statement sent through execute(query:context:) from a cancelled task runs nothing")
    func cancelledMarkedExecuteRunsNothing() async throws {
        let driver = try await connect()
        defer { driver.disconnect() }

        let failure = await Self.failure {
            var context = PluginStatementContext()
            context.isUserStatement = true
            _ = try await driver.execute(query: "CREATE TABLE stopped (a INTEGER)", context: context)
        }

        #expect(failure is CancellationError)
        #expect(try await Self.tables(on: driver).isEmpty)
    }

    // Host cleanup after a Stop runs in the cancelled task: an epilogue that turns foreign keys back on is one.
    @Test("A statement sent through execute(query:) still runs in a cancelled task")
    func cleanupStillRunsInCancelledTask() async throws {
        let driver = try await connect()
        defer { driver.disconnect() }

        let failure = await Self.failure {
            _ = try await driver.execute(query: "CREATE TABLE cleanup (a INTEGER)")
        }

        #expect(failure == nil)
        #expect(try await Self.tables(on: driver) == ["cleanup"])
    }

    // SQLite applies `PRAGMA foreign_keys` while it compiles the statement, before any step.
    @Test("A PRAGMA a cancelled task sent leaves the setting as it was")
    func cancelledPragmaChangesNothing() async throws {
        let driver = try await connect()
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "PRAGMA foreign_keys = ON")

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "PRAGMA foreign_keys = OFF", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }
        let setting = try await driver.execute(query: "PRAGMA foreign_keys").rows.first?.first?.asText

        #expect(failure is CancellationError)
        #expect(setting == "1")
    }

    // Cancels the task stepping the statement: a Stop that lands after the last check, when SQLite has already dropped
    // the interrupt sent while nothing ran.
    private static let stopHere: @convention(c) (
        OpaquePointer?, Int32, UnsafeMutablePointer<OpaquePointer?>?
    ) -> Void = { context, _, _ in
        withUnsafeCurrentTask { $0?.cancel() }
        sqlite3_result_int(context, 1)
    }

    private typealias ExtensionEntryPoint = @convention(c) (
        OpaquePointer?, UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>?, UnsafeRawPointer?
    ) -> Int32

    private static let registerStopHere: ExtensionEntryPoint = { db, _, _ in
        sqlite3_create_function(db, "stop_here", 0, SQLITE_UTF8, nil, SQLiteStopBeforeStatementTests.stopHere, nil, nil)
    }

    // The driver opens its own handle, so the function goes onto every handle opened while the driver connects.
    private func connectWithStopHere() async throws -> SQLitePluginDriver {
        let entry = unsafeBitCast(Self.registerStopHere, to: (@convention(c) () -> Void).self)
        #expect(sqlite3_auto_extension(entry) == SQLITE_OK)
        defer { sqlite3_cancel_auto_extension(entry) }
        return try await connect()
    }

    private static func failureInLiveTask(_ body: @escaping @Sendable () async throws -> Void) async -> (any Error)? {
        do {
            try await Task { try await body() }.value
            return nil
        } catch {
            return error
        }
    }

    @Test("A user write the Stop reaches after it started commits nothing, and host cleanup still commits")
    func stopAfterStartRollsBackTheWrite() async throws {
        let driver = try await connectWithStopHere()
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "CREATE TABLE kept (a INTEGER)")

        let userWrite = await Self.failureInLiveTask {
            _ = try await driver.executeUserQuery(
                query: "INSERT INTO kept VALUES (stop_here())", rowCap: nil, parameters: nil,
                context: PluginStatementContext()
            )
        }
        let afterUserWrite = try await driver.execute(query: "SELECT count(*) FROM kept").rows.first?.first?.asText
        let cleanup = await Self.failureInLiveTask {
            _ = try await driver.execute(query: "INSERT INTO kept VALUES (stop_here())")
        }
        let afterCleanup = try await driver.execute(query: "SELECT count(*) FROM kept").rows.first?.first?.asText

        #expect(userWrite is CancellationError)
        #expect(afterUserWrite == "0")
        #expect(cleanup == nil)
        #expect(afterCleanup == "1")
    }

    // A capped statement that starts with WITH streams, and can still write.
    @Test("A capped user write that streams commits nothing once the Stop reaches it after it started")
    func stopAfterStartRollsBackAStreamedWrite() async throws {
        let driver = try await connectWithStopHere()
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "CREATE TABLE kept (a INTEGER)")

        let userWrite = await Self.failureInLiveTask {
            _ = try await driver.executeUserQuery(
                query: "WITH x AS (SELECT stop_here() AS a) INSERT INTO kept SELECT a FROM x", rowCap: 10,
                parameters: nil, context: PluginStatementContext()
            )
        }
        let rows = try await driver.execute(query: "SELECT count(*) FROM kept").rows.first?.first?.asText

        #expect(userWrite is CancellationError)
        #expect(rows == "0")
    }

    // The reader leaving at its cap cancels the stream's task, after the write made every change in its first step.
    @Test("A capped write that streams keeps the rows it wrote when its reader leaves")
    func streamedWriteKeepsItsRowsWhenTheReaderLeaves() async throws {
        let path = directory.appendingPathComponent("stream.sqlite").path
        let backend = SQLiteLocalBackend(path: path)
        let driver = SQLitePluginDriver(
            config: DriverConnectionConfig(host: "", port: 0, username: "", password: "", database: path),
            backend: backend
        )
        try await driver.connect()
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "CREATE TABLE kept (a INTEGER)")

        let (elements, continuation) = AsyncThrowingStream.makeStream(
            of: PluginStreamElement.self, bufferingPolicy: .bufferingOldest(1)
        )
        // No spool, so the producer waits for the reader and is still stepping when the reader leaves.
        let spill = PluginRowSpill(continuation: continuation, budget: SpoolBudget(limit: 0))
        continuation.onTermination = { @Sendable _ in spill.abandon() }
        let producer = Task {
            try await backend.streamQuery(
                """
                WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 100000)
                INSERT INTO kept SELECT i FROM c RETURNING a
                """,
                rules: .unrestricted,
                into: spill
            )
        }
        var reader = elements.makeAsyncIterator()
        while let element = try await reader.next() {
            if case .rows = element { break }
        }
        producer.cancel()
        continuation.finish()
        _ = try? await producer.value
        let rows = try await driver.execute(query: "SELECT count(*) FROM kept").rows.first?.first?.asText

        #expect(rows == "100000")
    }
}

