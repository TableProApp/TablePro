//
//  RedisStopBeforeCommandTests.swift
//  RedisDriverTests
//

import Foundation
import TableProPluginKit
import Testing

// A command's cancellation generation opens on the connection's queue after the session moves back to its own
// database. A Stop that lands while that move's SELECT is out finds nothing running yet, and Redis cannot stop a
// command once it runs, so the user's command must not go out after it.
@Suite(.timeLimit(.minutes(1)))
struct RedisStopBeforeCommandTests {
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

    private static let moveHome = ["SELECT", "0"]

    // An app read that visits database 1 leaves the session there, so the user's next command moves it home first.
    private static func connectedAwayFromHome(trigger: Trigger) async throws
        -> (server: RedisScriptedServer, driver: RedisPluginDriver) {
        let server = try RedisScriptedServer(onCommand: { command in
            if command == Self.moveHome { trigger.fire() }
        })
        server.start()
        let driver = RedisPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "",
            password: "",
            database: "0",
            ssl: SSLConfiguration(mode: .disabled)
        ))
        do {
            try await driver.connect()
            try await RedisDatabaseVisit.$database.withValue(1) {
                _ = try await driver.execute(query: "GET seen")
            }
        } catch {
            server.close()
            throw error
        }
        return (server, driver)
    }

    private static func userCommand(_ command: String, on driver: RedisPluginDriver) async throws {
        _ = try await driver.executeUserQuery(
            query: command, rowCap: nil, parameters: nil, context: PluginStatementContext()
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

    @Test("A Stop while the session moves back to its database sends none of the user's command")
    func stopDuringMoveSendsNothing() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connectedAwayFromHome(trigger: trigger)
        defer {
            driver.disconnect()
            server.close()
        }
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { try await Self.userCommand("SET stopped 1", on: driver) }
        try await Self.userCommand("SET after 1", on: driver)

        let commands = server.commands
        #expect(failure is CancellationError)
        #expect(commands.contains(Self.moveHome))
        #expect(!commands.contains(["SET", "stopped", "1"]))
        #expect(commands.contains(["SET", "after", "1"]))
    }

    @Test("Cancelling the task while the session moves back to its database sends none of the user's command")
    func cancelDuringMoveSendsNothing() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connectedAwayFromHome(trigger: trigger)
        defer {
            driver.disconnect()
            server.close()
        }

        let (armed, arming) = AsyncStream<Void>.makeStream()
        let statement = Task {
            for await _ in armed { break }
            try await Self.userCommand("SET stopped 1", on: driver)
        }
        trigger.arm { statement.cancel() }
        arming.yield()
        arming.finish()
        let failure = await Self.failure { try await statement.value }

        let commands = server.commands
        #expect(failure is CancellationError)
        #expect(commands.contains(Self.moveHome))
        #expect(!commands.contains(["SET", "stopped", "1"]))
    }

    // A read the server never answered is sent again on a new connection, and a Stop while that connection opens
    // finds nothing running on it.
    @Test("A Stop while the connection reopens holds back the user's command the reopen would send again")
    func stopDuringReconnectHoldsBackTheReplay() async throws {
        let trigger = Trigger()
        let server = try RedisScriptedServer(answer: { session, command in
            if session == 0, command == ["GET", "replayed"] { return .hangUp }
            if session == 1, command.first?.uppercased() == "PING" { trigger.fire() }
            return .reply
        })
        server.start()
        defer { server.close() }
        let driver = RedisPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "",
            password: "",
            database: "0",
            ssl: SSLConfiguration(mode: .disabled)
        ))
        try await driver.connect()
        defer { driver.disconnect() }
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { try await Self.userCommand("GET replayed", on: driver) }

        let reopened = server.commands(inSession: 1)
        #expect(failure is CancellationError)
        #expect(reopened.contains(["PING"]))
        #expect(!reopened.contains(["GET", "replayed"]))
    }

    @Test("A command the host sends through execute(query:) is never held back by a Stop")
    func stopDoesNotHoldBackExecute() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connectedAwayFromHome(trigger: trigger)
        defer {
            driver.disconnect()
            server.close()
        }
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure { _ = try await driver.execute(query: "SET cleanup 1") }

        #expect(failure == nil)
        #expect(server.commands.contains(["SET", "cleanup", "1"]))
    }

    @Test("A Stop while the session moves home holds back a command execute(query:context:) carries as the user's")
    func stopHoldsBackMarkedExecute() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connectedAwayFromHome(trigger: trigger)
        defer {
            driver.disconnect()
            server.close()
        }
        trigger.arm { try? driver.cancelQuery() }
        var context = PluginStatementContext()
        context.isUserStatement = true

        let failure = await Self.failure { _ = try await driver.execute(query: "SET stopped 1", context: context) }

        #expect(failure is CancellationError)
        #expect(server.commands.contains(Self.moveHome))
        #expect(!server.commands.contains(["SET", "stopped", "1"]))
    }

    @Test("A command execute(query:context:) sends for the host is never held back by a Stop")
    func stopDoesNotHoldBackUnmarkedExecute() async throws {
        let trigger = Trigger()
        let (server, driver) = try await Self.connectedAwayFromHome(trigger: trigger)
        defer {
            driver.disconnect()
            server.close()
        }
        trigger.arm { try? driver.cancelQuery() }

        let failure = await Self.failure {
            _ = try await driver.execute(query: "SET cleanup 1", context: PluginStatementContext())
        }

        #expect(failure == nil)
        #expect(server.commands.contains(["SET", "cleanup", "1"]))
    }

    @Test("A user's SELECT a Stop already covers never goes out")
    func stoppedSelectSendsNothing() async throws {
        let server = try RedisScriptedServer()
        server.start()
        defer { server.close() }
        let connection = RedisPluginConnection(
            host: "127.0.0.1", port: server.port, password: nil, sslConfig: SSLConfiguration(mode: .disabled)
        )
        try await connection.connect()
        try await connection.finishConnecting()
        defer { connection.disconnect() }
        let tickets = PluginStatementTickets()
        let taken = RedisUserCommand.Admission(tickets: tickets, ticket: tickets.issue())
        tickets.stop { connection.cancelCurrentQuery() }

        let failure = await Self.failure {
            try await RedisUserCommand.$admission.withValue(taken) {
                try await connection.selectDatabase(2, scope: .session)
            }
        }

        #expect(failure is PluginStatementTickets.HeldBack)
        #expect(!server.commands.contains(["SELECT", "2"]))
    }

    // A held-back part never ran, so the command ends as stopped rather than as a partial write with an unknown part.
    @Test("A split write whose second part a Stop held back ends as stopped")
    func heldBackPartEndsAsStopped() async throws {
        let cluster = try await StubRedisCluster.connect(
            first: [.failure(PluginStatementTickets.HeldBack())],
            second: [.success(.integer(1))]
        )

        let failure = await Self.failure {
            _ = try await cluster.channel.executeCommand(["DEL", "a", "b"], scope: .session)
        }

        #expect(failure is PluginStatementTickets.HeldBack)
    }
}

