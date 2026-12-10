import Foundation
@testable import TableProMobile
import TableProPluginKit
import Testing

// A user statement waits for the connection actor, and `duckdb_interrupt` reaches only a query that runs: DuckDB clears
// it when the next one starts. So the statement reads the Stop once its turn comes.
struct DuckDBStopBeforeStatementTests {
    private static func connected() async throws -> DuckDBPluginDriver {
        let path = LocalDatabaseLocation.inMemoryPath
        let driver = DuckDBPluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "", database: path,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": path]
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

    private static func count(_ query: String, on driver: DuckDBPluginDriver) async throws -> String? {
        try await driver.execute(query: query).rows.first?.first?.asText
    }

    @Test("A user statement from a cancelled task runs nothing")
    func cancelledUserStatementRunsNothing() async throws {
        let driver = try await Self.connected()
        defer { driver.disconnect() }

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(query: "CREATE TABLE stopped (a INTEGER)", rowCap: nil, parameters: nil)
        }

        #expect(failure is CancellationError)
        #expect(
            try await Self.count("SELECT count(*) FROM information_schema.tables WHERE table_name = 'stopped'", on: driver)
                == "0"
        )
    }

    @Test("A parameterized user statement from a cancelled task runs nothing")
    func cancelledParameterizedStatementRunsNothing() async throws {
        let driver = try await Self.connected()
        defer { driver.disconnect() }
        _ = try await driver.execute(query: "CREATE TABLE kept (a VARCHAR)")

        let failure = await Self.failure {
            _ = try await driver.executeParameterized(query: "INSERT INTO kept VALUES (?)", parameters: [.text("stopped")])
        }

        #expect(failure is CancellationError)
        #expect(try await Self.count("SELECT count(*) FROM kept", on: driver) == "0")
    }

    @Test("A statement execute(query:context:) carries as the user's from a cancelled task runs nothing")
    func cancelledMarkedExecuteRunsNothing() async throws {
        let driver = try await Self.connected()
        defer { driver.disconnect() }
        var context = PluginStatementContext()
        context.isUserStatement = true
        let marked = context

        let failure = await Self.failure {
            _ = try await driver.execute(query: "CREATE TABLE stopped (a INTEGER)", context: marked)
        }

        #expect(failure is CancellationError)
        #expect(
            try await Self.count("SELECT count(*) FROM information_schema.tables WHERE table_name = 'stopped'", on: driver)
                == "0"
        )
    }

    // Host cleanup after a Stop runs in the cancelled task.
    @Test("A statement sent through execute(query:) still runs in a cancelled task")
    func cleanupStillRuns() async throws {
        let driver = try await Self.connected()
        defer { driver.disconnect() }

        let failure = await Self.failure {
            _ = try await driver.execute(query: "CREATE TABLE cleanup (a INTEGER)")
        }

        #expect(failure == nil)
        #expect(
            try await Self.count("SELECT count(*) FROM information_schema.tables WHERE table_name = 'cleanup'", on: driver)
                == "1"
        )
    }
}
