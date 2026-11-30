//
//  LibPQStopWhileQueuedTests.swift
//  PostgreSQLDriverTests
//

import Foundation
import TableProPluginKit
import Testing

// A user statement's cancellation generation opens only on the connection's queue. The read-only mode's begin goes
// out on that queue first, with no generation open, so a Stop that lands during it finds nothing running yet: it has
// to keep the statement after it off the server.
@Suite(.timeLimit(.minutes(1)))
struct LibPQStopWhileQueuedTests {
    private final class Trigger: @unchecked Sendable {
        private let lock = NSLock()
        private var action: (@Sendable () -> Void)?

        func arm(_ action: @escaping @Sendable () -> Void) {
            lock.withLock { self.action = action }
        }

        func fire() {
            let armed = lock.withLock { () -> (@Sendable () -> Void)? in
                defer { action = nil }
                return action
            }
            armed?()
        }
    }

    private static func connected(firingAtBegin trigger: Trigger) async throws
        -> (server: LibPQScriptedServer, driver: PostgreSQLPluginDriver) {
        let server = try LibPQScriptedServer(onQuery: { query in
            if query == LibPQReadOnlyTransaction.begin { trigger.fire() }
        })
        server.start()
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "postgres", password: "", database: "postgres"
        ))
        do {
            try await driver.connect()
        } catch {
            server.close()
            throw error
        }
        return (server, driver)
    }

    private static func readOnlyStatement(on driver: PostgreSQLPluginDriver) async throws {
        _ = try await driver.executeUserQuery(
            query: "SELECT 'stopped'",
            rowCap: nil,
            parameters: nil,
            context: PluginStatementContext(enforcesReadOnly: true)
        )
    }

    private static func failure(of body: () async throws -> Void) async -> (any Error)? {
        do {
            try await body()
            return nil
        } catch {
            return error
        }
    }

    @Test("A Stop during the read-only begin sends none of the statement and still rolls the begin back")
    func stopDuringReadOnlyBeginSendsNothing() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connected(firingAtBegin: trigger)
        defer {
            driver.disconnect()
            server.close()
        }
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { try await Self.readOnlyStatement(on: driver) }

        let queries = server.queries
        #expect(failure is CancellationError)
        #expect(queries.contains(LibPQReadOnlyTransaction.begin))
        #expect(!queries.contains("SELECT 'stopped'"))
        #expect(queries.last == LibPQReadOnlyTransaction.end)
    }

    @Test("Cancelling the task during the read-only begin sends none of the statement")
    func cancelDuringReadOnlyBeginSendsNothing() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connected(firingAtBegin: trigger)
        defer {
            driver.disconnect()
            server.close()
        }

        let (armed, arming) = AsyncStream<Void>.makeStream()
        let statement = Task {
            for await _ in armed { break }
            try await Self.readOnlyStatement(on: driver)
        }
        trigger.arm { statement.cancel() }
        arming.yield()
        arming.finish()
        let failure = await Self.failure { try await statement.value }

        let queries = server.queries
        #expect(failure is CancellationError)
        #expect(queries.contains(LibPQReadOnlyTransaction.begin))
        #expect(!queries.contains("SELECT 'stopped'"))
        #expect(queries.last == LibPQReadOnlyTransaction.end)
    }

    private static func userStatement(enforcesReadOnly: Bool) -> PluginStatementContext {
        var context = PluginStatementContext(enforcesReadOnly: enforcesReadOnly)
        context.isUserStatement = true
        return context
    }

    @Test("A Stop during the read-only begin holds back a statement execute(query:context:) carries as the user's")
    func stopDuringBeginHoldsBackMarkedExecute() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connected(firingAtBegin: trigger)
        defer {
            driver.disconnect()
            server.close()
        }
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure {
            _ = try await driver.execute(query: "SELECT 'stopped'", context: Self.userStatement(enforcesReadOnly: true))
        }

        let queries = server.queries
        #expect(failure is CancellationError)
        #expect(!queries.contains("SELECT 'stopped'"))
        #expect(queries.last == LibPQReadOnlyTransaction.end)
    }

    @Test("A statement execute(query:context:) carries as the user's from a cancelled task never goes out")
    func cancelledMarkedExecuteSendsNothing() async throws {
        let (server, driver) = try await Self.connected(firingAtBegin: Trigger())
        defer {
            driver.disconnect()
            server.close()
        }
        let context = Self.userStatement(enforcesReadOnly: false)
        let statement = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            _ = try await driver.execute(query: "SELECT 'stopped'", context: context)
        }
        let failure = await Self.failure { try await statement.value }

        #expect(failure is CancellationError)
        #expect(!server.queries.contains("SELECT 'stopped'"))
    }

    // A COMMIT runs the transaction's deferred triggers and constraint checks, and a cancel that lands then rolls the
    // whole transaction back (measured on PostgreSQL 18.7, apple/scripts/probes/check-stop-during-transaction-end.sh).
    // A Stop meant for the stopped statement can reach the driver only while the host runs its cleanup.
    private static func runningHostCleanup(
        with statement: String,
        _ cleanup: @escaping @Sendable (PostgreSQLPluginDriver) async throws -> Void
    ) async throws -> (failure: (any Error)?, cancels: Int) {
        let trigger = Trigger()
        let server = try LibPQScriptedServer(
            onQuery: { if $0 == statement { trigger.fire() } },
            answer: { $0 == statement ? .init(waitsForCancel: true, completion: statement) : nil }
        )
        server.start()
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "postgres", password: "", database: "postgres"
        ))
        defer {
            driver.disconnect()
            server.close()
        }
        try await driver.connect()
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { try await cleanup(driver) }
        return (failure, server.cancelRequests)
    }

    @Test("A Stop that reaches the driver while the host's COMMIT runs sends the server no cancel")
    func stopDuringHostCommitCancelsNothing() async throws {
        let outcome = try await Self.runningHostCleanup(with: "COMMIT") { try await $0.commitTransaction() }

        #expect(outcome.failure == nil)
        #expect(outcome.cancels == 0)
    }

    @Test("A Stop that reaches the driver while the host's ROLLBACK runs sends the server no cancel")
    func stopDuringHostRollbackCancelsNothing() async throws {
        let outcome = try await Self.runningHostCleanup(with: "ROLLBACK") { try await $0.rollbackTransaction() }

        #expect(outcome.failure == nil)
        #expect(outcome.cancels == 0)
    }

    @Test("A Stop that reaches the driver while a statement the host marks as its cleanup runs sends the server no cancel")
    func stopDuringMarkedHostCleanupCancelsNothing() async throws {
        var cleanup = PluginStatementContext()
        cleanup.isHostCleanup = true
        let statement = "ROLLBACK TO SAVEPOINT tp_cleanup"
        let outcome = try await Self.runningHostCleanup(with: statement) { [cleanup] driver in
            _ = try await driver.execute(query: statement, context: cleanup)
        }

        #expect(outcome.failure == nil)
        #expect(outcome.cancels == 0)
    }

    // The cancel meant for the stopped statement must be out before the host's COMMIT goes, so it reaches the server
    // while the session is idle, where PostgreSQL drops it, and not during the COMMIT.
    @Test("The host's COMMIT after a Stop waits until the Stop's cancel is out")
    func hostCommitWaitsForTheStopsCancel() async throws {
        let trigger = Trigger()
        let server = try LibPQScriptedServer(
            onQuery: { if $0 == "SELECT 'stopped'" { trigger.fire() } },
            answer: { $0 == "SELECT 'stopped'" ? .init(waitsForCancel: true) : nil },
            holdsCancelUntil: "COMMIT"
        )
        server.start()
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "postgres", password: "", database: "postgres"
        ))
        defer {
            driver.disconnect()
            server.close()
        }
        try await driver.connect()
        trigger.arm { try? driver.cancelQuery() }

        let stopped = await Self.failure { _ = try await driver.execute(query: "SELECT 'stopped'") }
        let committed = await Self.failure { try await driver.commitTransaction() }

        let events = server.events
        let cancelOut = try #require(events.firstIndex(of: "cancel closed"))
        let commit = try #require(events.firstIndex(of: "query COMMIT"))
        #expect(stopped != nil)
        #expect(committed == nil)
        #expect(cancelOut < commit)
    }
}
