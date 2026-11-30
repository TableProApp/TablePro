//
//  MySQLStopBeforeStatementTests.swift
//  MySQLDriverTests
//

import Foundation
import TableProPluginKit
import Testing

// Stop reaches a statement through the cancellation generation its connection opens on its own queue. A Stop that lands
// after the driver took a user statement and before that generation opens must still keep the statement off the server.
@Suite(.timeLimit(.minutes(1)))
struct MySQLStopBeforeStatementTests {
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

    // Connection id 0 leaves Stop no thread to kill, so it never dials a second connection this server cannot answer.
    private static func server(firingAt statement: @escaping @Sendable (String) -> Bool, trigger: Trigger) throws
        -> PlaintextMySQLServer {
        try PlaintextMySQLServer(asksForCleartext: false, connectionId: 0, onQuery: { query in
            if statement(query) { trigger.fire() }
        })
    }

    private static func driver(port: Int) -> MySQLPluginDriver {
        MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: port,
            username: "app",
            password: "app-password",
            database: "",
            ssl: SSLConfiguration(mode: .disabled)
        ))
    }

    private static func failure(of body: () async throws -> Void) async -> (any Error)? {
        do {
            try await body()
            return nil
        } catch {
            return error
        }
    }

    // The released connection is taken back inside the statement's call, and `SET NAMES` is part of that sign-in.
    private static func stoppingWhileReacquiring(
        run: @escaping @Sendable (MySQLPluginDriver) async throws -> Void
    ) async throws -> (failure: (any Error)?, queries: [String]) {
        let trigger = Trigger()
        let server = try Self.server(firingAt: { $0.hasPrefix("SET NAMES") }, trigger: trigger)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.releaseIdleResource()
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { try await run(driver) }
        _ = try await driver.executeUserQuery(
            query: "SELECT 'next'", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )
        driver.disconnect()

        let queries = await sessions.last?.queries ?? []
        #expect(queries.contains { $0.hasPrefix("SET NAMES") })
        #expect(queries.contains("SELECT 'next'"))
        return (failure, queries)
    }

    @Test("A Stop while the driver takes its released connection back sends none of the statement")
    func stopDuringReacquireSendsNothing() async throws {
        let outcome = try await Self.stoppingWhileReacquiring { driver in
            _ = try await driver.executeUserQuery(
                query: "SELECT 'stopped'", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }

        #expect(outcome.failure is CancellationError)
        #expect(!outcome.queries.contains("SELECT 'stopped'"))
    }

    @Test("A Stop before a capped read reaches its connection sends none of the read")
    func stopDuringReacquireHoldsBackBoundedRead() async throws {
        let outcome = try await Self.stoppingWhileReacquiring { driver in
            _ = try await driver.executeBoundedQuery(
                query: "SELECT 'capped'", rowCap: 100, context: PluginStatementContext()
            )
        }

        #expect(outcome.failure is CancellationError)
        #expect(!outcome.queries.contains("SELECT 'capped'"))
    }

    @Test("A Stop before a parameterized statement reaches its connection never prepares it")
    func stopDuringReacquireHoldsBackParameterized() async throws {
        let outcome = try await Self.stoppingWhileReacquiring { driver in
            _ = try await driver.executeParameterized(
                query: "UPDATE t SET a = ?", parameters: [.text("x")], context: PluginStatementContext()
            )
        }

        #expect(outcome.failure is CancellationError)
        #expect(!outcome.queries.contains("UPDATE t SET a = ?"))
    }

    private static var userStatement: PluginStatementContext {
        var context = PluginStatementContext()
        context.isUserStatement = true
        return context
    }

    @Test("A Stop holds back a user's statement sent through execute(query:context:)")
    func stopDuringReacquireHoldsBackMarkedExecute() async throws {
        let outcome = try await Self.stoppingWhileReacquiring { driver in
            _ = try await driver.execute(query: "UPDATE t SET a = 1", context: Self.userStatement)
        }

        #expect(outcome.failure is CancellationError)
        #expect(!outcome.queries.contains("UPDATE t SET a = 1"))
    }

    // A script's statements and the cleanup that has to run after Stop share `execute(query:)`. Only one the host
    // marks as the user's is held back.
    @Test("A Stop never holds back a statement sent through execute(query:)")
    func stopDoesNotHoldBackExecute() async throws {
        let outcome = try await Self.stoppingWhileReacquiring { driver in
            _ = try await driver.execute(query: "DO 'cleanup'")
        }

        #expect(outcome.failure == nil)
        #expect(outcome.queries.contains("DO 'cleanup'"))
    }

    @Test("Cancelling the task while the driver takes its released connection back sends none of the statement")
    func taskCancelDuringReacquireSendsNothing() async throws {
        let trigger = Trigger()
        let server = try Self.server(firingAt: { $0.hasPrefix("SET NAMES") }, trigger: trigger)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.releaseIdleResource()

        let (armed, arming) = AsyncStream<Void>.makeStream()
        let statement = Task {
            for await _ in armed { break }
            _ = try await driver.executeUserQuery(
                query: "SELECT 'stopped'", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }
        trigger.arm { statement.cancel() }
        arming.yield()
        arming.finish()
        let failure = await Self.failure { try await statement.value }
        driver.disconnect()

        let queries = await sessions.last?.queries ?? []
        #expect(failure is CancellationError)
        #expect(queries.contains { $0.hasPrefix("SET NAMES") })
        #expect(!queries.contains("SELECT 'stopped'"))
    }

    @Test("A Stop during the read-only mode's begin sends none of the statement and still rolls the begin back")
    func stopDuringReadOnlyBeginSendsNothing() async throws {
        let trigger = Trigger()
        let server = try Self.server(firingAt: { $0 == "START TRANSACTION READ ONLY" }, trigger: trigger)
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "SELECT 'stopped'",
                rowCap: nil,
                parameters: nil,
                context: PluginStatementContext(enforcesReadOnly: true)
            )
        }
        driver.disconnect()

        let queries = await session.queries
        #expect(failure is CancellationError)
        #expect(queries.contains("START TRANSACTION READ ONLY"))
        #expect(!queries.contains("SELECT 'stopped'"))
        #expect(queries.last == "ROLLBACK")
    }

    @Test("A statement a Stop held back releases nothing the session holds")
    func heldBackStatementKeepsTheFootprint() async throws {
        let trigger = Trigger()
        let server = try Self.server(firingAt: { $0 == "START TRANSACTION READ ONLY" }, trigger: trigger)
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.executeUserQuery(
            query: "SELECT GET_LOCK('job', 1)", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "SELECT RELEASE_ALL_LOCKS()",
                rowCap: nil,
                parameters: nil,
                context: PluginStatementContext(enforcesReadOnly: true)
            )
        }
        let release = try await driver.releaseIdleResource()
        driver.disconnect()

        let queries = await session.queries
        #expect(failure is CancellationError)
        #expect(!queries.contains("SELECT RELEASE_ALL_LOCKS()"))
        #expect(!release.didRelease)
    }

    @Test("A read-only begin the server refused releases nothing the session holds")
    func refusedReadOnlyBeginKeepsTheFootprint() async throws {
        let server = try PlaintextMySQLServer(
            asksForCleartext: false, connectionId: 0, refuses: { $0 == "START TRANSACTION READ ONLY" }
        )
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.executeUserQuery(
            query: "SELECT GET_LOCK('job', 1)", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "SELECT RELEASE_ALL_LOCKS()",
                rowCap: nil,
                parameters: nil,
                context: PluginStatementContext(enforcesReadOnly: true)
            )
        }
        let release = try await driver.releaseIdleResource()
        driver.disconnect()

        let queries = await session.queries
        #expect(failure != nil)
        #expect(!queries.contains("SELECT RELEASE_ALL_LOCKS()"))
        #expect(!release.didRelease)
    }

    @Test("A statement a Stop held back takes nothing it would have taken, so the session still releases")
    func heldBackStatementTakesNothing() async throws {
        let trigger = Trigger()
        let server = try Self.server(firingAt: { $0.hasPrefix("SET NAMES") }, trigger: trigger)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.releaseIdleResource()
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "LOCK TABLES t WRITE", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }
        let release = try await driver.releaseIdleResource()
        driver.disconnect()

        let queries = await sessions.last?.queries ?? []
        #expect(failure is CancellationError)
        #expect(!queries.contains("LOCK TABLES t WRITE"))
        #expect(release.didRelease)
    }

    // The row cap's reset is a round trip of its own, after the statement's generation opened.
    @Test("A Stop during the round trip that resets the row cap sends none of the statement and releases nothing")
    func stopDuringLimitResetKeepsTheFootprint() async throws {
        let trigger = Trigger()
        let server = try Self.server(
            firingAt: { $0.uppercased().hasPrefix("SET") && $0.uppercased().contains("SQL_SELECT_LIMIT") },
            trigger: trigger
        )
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.executeUserQuery(
            query: "SELECT GET_LOCK('job', 1)", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )
        _ = try await driver.executeUserQuery(
            query: "SELECT id FROM t", rowCap: 5, parameters: nil, context: PluginStatementContext()
        )
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "SELECT RELEASE_ALL_LOCKS()", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }
        let release = try await driver.releaseIdleResource()
        driver.disconnect()

        let queries = await session.queries
        #expect(queries.contains { $0.uppercased().contains("SQL_SELECT_LIMIT") })
        #expect(failure is CancellationError)
        #expect(!queries.contains("SELECT RELEASE_ALL_LOCKS()"))
        #expect(!release.didRelease)
    }

    @Test("A held-back statement's reading is taken back whole only while no other statement read the session since")
    func heldBackReadingYieldsToALaterOne() {
        let features = MySQLLexicalFeatures.features(for: .mysql, noBackslashEscapes: false)
        var alone = MySQLFootprintLedger()
        let only = alone.observe("LOCK TABLES a WRITE", lexicalFeatures: features)
        alone.takeBack(only)

        var overlapped = MySQLFootprintLedger()
        let held = overlapped.observe("LOCK TABLES a WRITE", lexicalFeatures: features)
        _ = overlapped.observe("LOCK TABLES b WRITE", lexicalFeatures: features)
        overlapped.takeBack(held)

        #expect(alone.footprint == MySQLSessionFootprint())
        #expect(overlapped.footprint.hasLockedTables)
    }

    // The host ends the transaction a Stop left open, or puts the session back, and a Stop meant for the stopped
    // statement can reach the driver only then. A capped read left `SQL_SELECT_LIMIT` set, so the cleanup first resets it.
    private static func runningHostCleanup(
        _ cleanup: @escaping @Sendable (MySQLPluginDriver) async throws -> Void
    ) async throws -> (failure: (any Error)?, queries: [String]) {
        let trigger = Trigger()
        let server = try Self.server(
            firingAt: { $0.uppercased().hasPrefix("SET") && $0.uppercased().contains("SQL_SELECT_LIMIT") },
            trigger: trigger
        )
        defer { server.close() }
        async let session = server.serveOneSession()
        let driver = Self.driver(port: server.port)
        try await driver.connect()
        _ = try await driver.executeUserQuery(
            query: "SELECT id FROM t", rowCap: 5, parameters: nil, context: PluginStatementContext()
        )
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { try await cleanup(driver) }
        driver.disconnect()

        return (failure, await session.queries)
    }

    @Test("A Stop that reaches the driver while the host's ROLLBACK resets the row cap still sends the ROLLBACK")
    func stopDuringHostRollbackStillRollsBack() async throws {
        let outcome = try await Self.runningHostCleanup { try await $0.rollbackTransaction() }

        #expect(outcome.failure == nil)
        #expect(outcome.queries.contains("ROLLBACK"))
    }

    @Test("A Stop that reaches the driver while the host's COMMIT resets the row cap still sends the COMMIT")
    func stopDuringHostCommitStillCommits() async throws {
        let outcome = try await Self.runningHostCleanup { try await $0.commitTransaction() }

        #expect(outcome.failure == nil)
        #expect(outcome.queries.contains("COMMIT"))
    }

    @Test("A Stop that reaches the driver while a statement the host marks as its cleanup resets the row cap still sends it")
    func stopDuringMarkedHostCleanupStillSendsIt() async throws {
        var cleanup = PluginStatementContext()
        cleanup.isHostCleanup = true
        let outcome = try await Self.runningHostCleanup { [cleanup] driver in
            _ = try await driver.execute(query: "SET FOREIGN_KEY_CHECKS = 1", context: cleanup)
        }

        #expect(outcome.failure == nil)
        #expect(outcome.queries.contains("SET FOREIGN_KEY_CHECKS = 1"))
    }
}
