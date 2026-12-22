//
//  IdentityInsertSessionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct Refusal: Error, Equatable {
    let sql: String
}

private final class IdentityDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var refusedOffs: Int
    private let refusesOn: Bool
    private var state: PluginSessionTransactionState
    private var cancelledAtSend: [Bool] = []
    var refusedStatements: Set<String> = []

    init(refusedOffs: Int = 0, refusesOn: Bool = false, state: PluginSessionTransactionState = .idle) {
        self.refusedOffs = refusedOffs
        self.refusesOn = refusesOn
        self.state = state
    }

    var events: [String] { lock.withLock { log } }
    var sendsSawCancellation: [Bool] { lock.withLock { cancelledAtSend } }
    var supportsTransactions: Bool { true }

    func sessionTransactionState() async -> PluginSessionTransactionState { lock.withLock { state } }
    func disconnect() { lock.withLock { log.append("disconnect") } }

    // As SQL Server answers once the connection is gone.
    func loseConnection() {
        lock.withLock {
            state = .unknown
            refusedOffs = .max
        }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        let isCancelled = Task.isCancelled
        let isRefused = lock.withLock { () -> Bool in
            log.append(query)
            cancelledAtSend.append(isCancelled)
            if refusedStatements.contains(query) { return true }
            if query.hasSuffix(" ON") { return refusesOn }
            guard query.hasSuffix(" OFF"), refusedOffs > 0 else { return false }
            refusedOffs -= 1
            return true
        }
        if isRefused { throw Refusal(sql: query) }
        return .empty
    }
}

@MainActor
private final class IdentityOpener {
    private let connection: DatabaseConnection
    private var waiting: [IdentityDriver]

    init(_ connection: DatabaseConnection, _ drivers: [IdentityDriver]) {
        self.connection = connection
        waiting = drivers
    }

    func open() async throws -> DatabaseDriver {
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: waiting.removeFirst())
        try await adapter.connect()
        return adapter
    }
}

struct IdentityInsertSessionTests {
    private let orders = ExplicitIdentityInsert.sessionStatements(for: "orders")
    private let people = ExplicitIdentityInsert.sessionStatements(for: "people")

    private func adapter(_ driver: IdentityDriver) async throws -> PluginDriverAdapter {
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: driver)
        try await adapter.connect()
        return adapter
    }

    @Test("A session turned on is turned off once, and a second table turns the first off")
    func oneTableAtATime() async throws {
        let driver = IdentityDriver()

        try await IdentityInsertSession.withSession(on: adapter(driver)) { session in
            try await session.turnOn(orders)
            try await session.turnOn(orders)
            try await session.turnOn(people)
            await session.close()
            await session.close()
        }

        #expect(driver.events == [orders.open, orders.close, people.open, people.close])
    }

    @Test("A refused ON throws the server's error, and nothing is turned off")
    func refusedOnThrows() async throws {
        let driver = IdentityDriver(refusesOn: true)

        await #expect(throws: Refusal(sql: orders.open)) {
            try await IdentityInsertSession.withSession(on: adapter(driver)) { try await $0.turnOn(orders) }
        }

        #expect(driver.events == [orders.open])
    }

    @Test("A body that throws still turns the setting off")
    func throwingBodyTurnsItOff() async throws {
        let driver = IdentityDriver()

        await #expect(throws: CancellationError.self) {
            try await IdentityInsertSession.withSession(on: adapter(driver)) { session in
                try await session.turnOn(orders)
                throw CancellationError()
            }
        }

        #expect(driver.events == [orders.open, orders.close])
    }

    @Test("A stopped task still sends OFF, outside its cancellation")
    func stoppedTaskTurnsItOff() async throws {
        let driver = IdentityDriver()
        let adapter = try await adapter(driver)

        try await Task {
            try await IdentityInsertSession.withSession(on: adapter) { session in
                try await session.turnOn(orders)
                withUnsafeCurrentTask { $0?.cancel() }
                await session.close()
            }
        }.value

        #expect(driver.events == [orders.open, orders.close])
        #expect(driver.sendsSawCancellation == [false, false])
    }

    @Test("A task already stopped sends no ON")
    func stoppedTaskSendsNoOn() async throws {
        let driver = IdentityDriver()
        let adapter = try await adapter(driver)

        await #expect(throws: CancellationError.self) {
            try await Task {
                withUnsafeCurrentTask { $0?.cancel() }
                try await IdentityInsertSession.withSession(on: adapter) { try await $0.turnOn(orders) }
            }.value
        }

        #expect(driver.events.isEmpty)
    }

    @Test("An OFF refused once goes through when the lease settles, and the connection stays open")
    func refusedOffIsRetried() async throws {
        let driver = IdentityDriver(refusedOffs: 1)
        let adapter = try await adapter(driver)

        try await IdentityInsertSession.withSession(on: adapter) { session in
            try await session.turnOn(orders)
            await session.close()
        }

        #expect(driver.events == [orders.open, orders.close, orders.close])
        #expect(adapter.status == .connected)
    }

    @Test("A session that will not turn the setting off is closed, after the body has ended")
    func unsettledSessionIsClosed() async throws {
        let driver = IdentityDriver(refusedOffs: .max)
        let adapter = try await adapter(driver)

        try await IdentityInsertSession.withSession(on: adapter) { session in
            try await session.turnOn(orders)
            await session.close()
            #expect(adapter.status == .connected)
        }

        #expect(driver.events == [orders.open, orders.close, orders.close, "disconnect"])
        #expect(adapter.status == .disconnected)
    }

    @Test("Closing a session that held a transaction says its rows are gone")
    func closingAnOpenTransactionIsReported() async throws {
        let driver = IdentityDriver(refusedOffs: .max, state: .inTransaction)
        let adapter = try await adapter(driver)

        await #expect(throws: IdentityInsertSessionClosedError.self) {
            try await IdentityInsertSession.withSession(on: adapter) { try await $0.turnOn(orders) }
        }

        #expect(adapter.status == .disconnected)
    }

    @Test("A lost transaction is reported over the failure that came first, which stays beside it", arguments: [true, false])
    func lostTransactionKeepsTheFirstFailure(isThrown: Bool) async throws {
        let adapter = try await adapter(IdentityDriver(refusedOffs: .max, state: .inTransaction))
        let first = Refusal(sql: "INSERT")

        let error = await #expect(throws: IdentityInsertSessionClosedError.self) {
            _ = try await IdentityInsertSession.withSession(on: adapter, failure: { $0 }) { session -> Refusal? in
                try await session.turnOn(orders)
                if isThrown { throw first }
                return first
            }
        }

        #expect(error?.firstFailure as? Refusal == first)
        #expect(error?.localizedDescription.contains(first.localizedDescription) == true)
    }

    @Test("A Stop does not hide that the transaction was lost, and is not shown as a reason", arguments: [
        CancellationError(), PluginImportCancellationError()
    ] as [any Error])
    func lostTransactionOutranksAStop(stop: any Error) async throws {
        let adapter = try await adapter(IdentityDriver(refusedOffs: .max, state: .inTransaction))

        let error = await #expect(throws: IdentityInsertSessionClosedError.self) {
            try await IdentityInsertSession.withSession(on: adapter) { session in
                try await session.turnOn(orders)
                throw stop
            }
        }

        #expect(error?.localizedDescription == IdentityInsertSessionClosedError().localizedDescription)
    }

    @Test("A session that cannot answer is not idle: its rows are reported unconfirmed")
    func unansweredSessionIsUnconfirmed() async throws {
        let driver = IdentityDriver()
        let adapter = try await adapter(driver)

        let error = await #expect(throws: IdentityInsertSessionClosedError.self) {
            try await IdentityInsertSession.withSession(on: adapter) { session in
                try await session.turnOn(orders)
                driver.loseConnection()
            }
        }

        #expect(error?.loss == .unconfirmed)
    }

    @Test("A COMMIT the server answered is remembered, so an OFF lost after it reports nothing lost")
    func committedThenLostConnection() async throws {
        let driver = IdentityDriver()
        let adapter = try await adapter(driver)

        try await IdentityInsertSession.withSession(on: adapter) { session in
            try await session.turnOn(orders)
            session.record(.committed)
            driver.loseConnection()
        }

        #expect(driver.events.last == "disconnect")
    }

    @Test(
        "A table the session already held is turned back on once this one lets the setting go",
        arguments: [ExplicitIdentityInsert.sessionStatements(for: "people"), ExplicitIdentityInsert.sessionStatements(for: "orders")]
    )
    func restoresTheDisplacedTable(held: ExplicitIdentityInsert.SessionStatements) async throws {
        let driver = IdentityDriver()
        let adapter = try await adapter(driver)
        _ = try await adapter.execute(query: held.open)

        try await IdentityInsertSession.withSession(on: adapter) { try await $0.turnOn(orders) }

        #expect(driver.events == [held.open, orders.open, orders.close, held.open])
        #expect(adapter.identityInsertHolder == .table(held == people ? "people" : "orders"))
    }

    @Test("A table the user turned off before the copy is not turned back on")
    func noRestoreAfterTheUsersOff() async throws {
        let driver = IdentityDriver()
        let adapter = try await adapter(driver)
        _ = try await adapter.execute(query: people.open)
        _ = try await adapter.execute(query: people.close)

        try await IdentityInsertSession.withSession(on: adapter) { try await $0.turnOn(orders) }

        #expect(driver.events == [people.open, people.close, orders.open, orders.close])
    }

    @Test("A session the setting will not leave is closed with nothing turned back on")
    func noRestoreOnAClosedSession() async throws {
        let driver = IdentityDriver(refusedOffs: .max)
        let adapter = try await adapter(driver)
        _ = try await adapter.execute(query: people.open)

        _ = try? await IdentityInsertSession.withSession(on: adapter) { try await $0.turnOn(orders) }

        #expect(driver.events == [people.open, orders.open, orders.close, "disconnect"])
    }

    private func holder(_ texts: [String], _ start: ExplicitIdentityInsert.Holder) -> ExplicitIdentityInsert.Holder {
        ExplicitIdentityInsert.holder(after: texts, from: start)
    }

    @Test("The holder follows a text that is one switch, quoted names included")
    func holderReading() {
        #expect(holder(["set identity_insert dbo.a on"], .none) == .table("dbo.a"))
        #expect(holder(["SET IDENTITY_INSERT [dbo].[a b] ON;"], .none) == .table("[dbo].[a b]"))
        #expect(holder(["SET IDENTITY_INSERT \"S\".\"T\" OFF"], .table("s.t")) == .none)
        #expect(holder(["SET IDENTITY_INSERT b OFF"], .table("a")) == .table("a"))
        #expect(holder(["SELECT 1"], .table("a")) == .table("a"))
    }

    @Test("A switch that may not have run leaves the setting unknown", arguments: [
        "SELECT 'SET IDENTITY_INSERT dbo.orders ON'",
        "-- SET IDENTITY_INSERT dbo.orders ON\nSELECT 1",
        "EXECUTE IMMEDIATE 'SET IDENTITY_INSERT \"S\".\"T\" ON'",
        "IF 1 = 0 SET IDENTITY_INSERT dbo.orders ON",
        "SET IDENTITY_INSERT dbo.orders ON; INSERT INTO dbo.orders (id) VALUES (1)",
        "EXEC sp_toggle_identity_insert 'a'",
    ])
    func holderIgnoresTextThatMayNotRun(text: String) {
        #expect(holder([text], .table("a")) == .unknown)
    }

    @Test("An OFF for the held table under another spelling leaves the setting unknown")
    func holderCannotTellASchemaApart() {
        #expect(holder(["SET IDENTITY_INSERT people OFF"], .table("dbo.people")) == .unknown)
        #expect(holder(["SET IDENTITY_INSERT [People] OFF"], .table("people")) == .unknown)
        #expect(holder(["SET IDENTITY_INSERT [ab] OFF"], .table("[a b]")) == .table("[a b]"))
        #expect(holder(["SET IDENTITY_INSERT [a]]b] OFF"], .table("[a]]b]")) == .none)
    }

    @Test("Where a schema switch moves bare names, a bare name is held with the schema it ran in")
    func holderQualifiesABareName() {
        let on = ExplicitIdentityInsert.holder(
            after: ["SET IDENTITY_INSERT orders ON"], from: .none, bareNamesMove: true, bareNamesIn: "A\"B"
        )
        #expect(on == .table("\"A\"\"B\".orders"))
        let off = ExplicitIdentityInsert.holder(
            after: ["SET IDENTITY_INSERT orders OFF"], from: on, bareNamesMove: true, bareNamesIn: "A\"B"
        )
        #expect(off == .none)
        let elsewhere = ExplicitIdentityInsert.holder(
            after: ["SET IDENTITY_INSERT orders OFF"], from: on, bareNamesMove: true, bareNamesIn: "B"
        )
        #expect(elsewhere == .unknown)
        let unread = ExplicitIdentityInsert.holder(
            after: ["SET IDENTITY_INSERT orders ON"], from: .none, bareNamesMove: true, bareNamesIn: nil
        )
        #expect(unread == .unknown)
    }

    @Test("A name with a statement break in it is never read as a table to turn back on")
    func holderRefusesABrokenName() {
        #expect(holder(["SET IDENTITY_INSERT [a;DROP TABLE t] ON"], .none) == .unknown)
    }

    @Test("A switch the server refused is not remembered as the session's")
    func refusedSwitchIsNotRemembered() async throws {
        let driver = IdentityDriver()
        driver.refusedStatements = ["SET IDENTITY_INSERT orders ON"]
        let adapter = try await adapter(driver)
        _ = try await adapter.execute(query: "SET IDENTITY_INSERT people ON")

        _ = try? await adapter.execute(query: "SET IDENTITY_INSERT orders ON")

        #expect(adapter.identityInsertHolder != .table("orders"))
    }

    @MainActor @Test("The pool opens a new connection after the one that kept the setting")
    func closedSessionLeavesThePool() async throws {
        let connection = TestFixtures.makeConnection(database: "app", type: .mssql)
        let scope = DatabaseScope(connectionId: connection.id, database: "app", schema: nil)
        let stuck = IdentityDriver(refusedOffs: .max)
        let fresh = IdentityDriver()
        let opener = IdentityOpener(connection, [stuck, fresh])
        DatabaseManager.shared.injectSession(
            ConnectionSession(
                connection: connection,
                driver: PluginDriverAdapter(connection: connection, pluginDriver: IdentityDriver())
            ),
            for: connection.id
        )
        defer { DatabaseManager.shared.removeSession(for: connection.id) }
        let pool = MetadataConnectionPool.isolatedForTesting(openDriver: { _ in try await opener.open() })
        defer { pool.closeAll(connectionId: connection.id) }
        let orders = orders

        try await pool.withDriver(scope: scope, workload: .bulk) { driver in
            try await IdentityInsertSession.withSession(on: driver) { session in
                try await session.turnOn(orders)
                await session.close()
            }
        }
        try await pool.withDriver(scope: scope, workload: .bulk) { driver in
            _ = try await driver.execute(query: "SELECT 1")
        }

        #expect(stuck.events == [orders.open, orders.close, orders.close, "disconnect"])
        #expect(fresh.events == ["SELECT 1"])
    }
}
