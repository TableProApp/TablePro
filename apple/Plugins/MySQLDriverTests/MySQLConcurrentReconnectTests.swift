//
//  MySQLConcurrentReconnectTests.swift
//  MySQLDriverTests
//

import Darwin
import Foundation
import TableProPluginKit
import TableProTestSupport
import Testing

// A server, or anyone between it and the app, hangs up on the first session as soon as a catalog read reaches it, with
// the other reads of the schema load queued behind it on the same connection.
@Suite(.timeLimit(.minutes(1)))
struct MySQLConcurrentReconnectTests {
    // Thread timing decides how many reads meet the dead connection, so one round proves little.
    @Test("Reads that lose the same connection share the one that replaces it", arguments: 1...20)
    func oneLostConnectionIsReplacedOnce(round: Int) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "information_schema")
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        // The three reads SchemaService.runLoad starts together.
        let tables = Task.detached { try await driver.fetchTables(schema: nil).count }
        let routines = Task.detached { try await driver.fetchRoutines(schema: nil).count }
        let triggers = Task.detached { try await driver.fetchAllTriggers(schema: nil).count }
        let answers = await [tables.result, routines.result, triggers.result]
        driver.disconnect()

        #expect(answers.allSatisfy { answer in (try? answer.get()) != nil })
        // The session the server dropped and the one that took its place.
        #expect(server.sessionCount == 2)
    }

    // Each read takes its turn as the one whose statement reaches the server first and is cut, and the other two start
    // while that statement is still unanswered: they meet the dropped session, the moment it is retired, or its
    // replacement.
    @Test("Whichever read the server cuts, all three are answered on the one replacement", arguments: SchemaLoadRead.allCases)
    func everyCutReadSharesTheReplacement(cut: SchemaLoadRead) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: cut.catalogTable, holdsTheCut: true)
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        let first = cut.start(on: driver)
        try await waitUntil { server.isHoldingTheCut }
        let others = SchemaLoadRead.allCases.filter { $0 != cut }.map { $0.start(on: driver) }
        server.dropTheCut()
        var answers = [await first.result]
        for other in others {
            answers.append(await other.result)
        }
        driver.disconnect()

        #expect(answers.allSatisfy { answer in (try? answer.get()) != nil })
        #expect(server.sessionCount == 2)
    }

    // Thread timing decides whether the ping ends before or after the replacement's BEGIN, so one round proves little.
    @Test("A ping that loses the connection with a read leaves the answer and the new session to it", arguments: 1...20)
    func pingBehindTheCutRead(round: Int) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "information_schema", holdsTheCut: true)
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        let read = SchemaLoadRead.tables.start(on: driver)
        try await waitUntil { server.isHoldingTheCut }
        let ping = Task.detached { try await driver.ping() }
        try await waitUntil { driver.operationsInProgress == 2 }
        server.dropTheCut()
        let answer = await read.result
        _ = try await driver.execute(query: "BEGIN")
        let pinged = await ping.result
        let release = try await driver.releaseIdleResource()
        driver.disconnect()

        #expect(throws: Never.self) { try answer.get() }
        #expect(throws: Never.self) { try pinged.get() }
        #expect(server.sessionCount == 2)
        #expect(!release.didRelease)
        #expect(release.reason != nil)
    }

    @Test("A ping that loses the connection on its own reports it")
    func pingAloneOnTheCutConnection() async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "SELECT 1", matchesWholeQuery: true)
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        let ping = await Task.detached { try await driver.ping() }.result
        driver.disconnect()

        #expect(throws: MariaDBPluginError.self) { try ping.get() }
        #expect(server.sessionCount == 1)
    }

    @Test("A connection lost on the question connect asks fails to connect, with nothing sent after it")
    func connectionLostWhileConnecting() async throws {
        let server = try ConnectionDroppingMySQLServer(
            closesFirstSessionOn: MySQLCommentRules.probe, matchesWholeQuery: true
        )
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)

        let connected = await Task.detached { try await driver.connect() }.result
        driver.disconnect()

        #expect(throws: MariaDBPluginError.self) { try connected.get() }
        #expect(server.sessionCount == 1)
        #expect(server.queries.last?.text == MySQLCommentRules.probe)
    }

    @Test("A ping while the replacement signs in leaves the answer to the read that asked for it")
    func pingDuringTheReplacement() async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "information_schema", replacements: [.held])
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        let read = SchemaLoadRead.tables.start(on: driver)
        try await waitUntil { server.sessionCount == 2 }
        let ping = await Task.detached { try await driver.ping() }.result
        server.admitTheReplacement()
        let answer = await read.result
        driver.disconnect()

        #expect(throws: Never.self) { try ping.get() }
        #expect(throws: Never.self) { try answer.get() }
    }

    @Test("A ping after the replacement failed reports the connection lost")
    func pingAfterTheReplacementFailed() async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "information_schema", replacements: [.refused])
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        let answer = await SchemaLoadRead.tables.start(on: driver).result
        let ping = await Task.detached { try await driver.ping() }.result
        driver.disconnect()

        #expect(throws: (any Error).self) { try answer.get() }
        #expect(throws: MariaDBPluginError.self) { try ping.get() }
    }

    @Test("A ping while a second replacement signs in, after the first was refused, waits for its answer too")
    func pingDuringTheSecondReplacement() async throws {
        let server = try ConnectionDroppingMySQLServer(
            closesFirstSessionOn: "information_schema", replacements: [.refused, .held]
        )
        defer { server.close() }
        server.start()
        let driver = Self.driver(on: server)
        try await driver.connect()

        _ = await SchemaLoadRead.tables.start(on: driver).result
        let read = SchemaLoadRead.tables.start(on: driver)
        try await waitUntil { server.sessionCount == 3 }
        let ping = await Task.detached { try await driver.ping() }.result
        server.admitTheReplacement()
        let answer = await read.result
        driver.disconnect()

        #expect(throws: Never.self) { try ping.get() }
        #expect(throws: Never.self) { try answer.get() }
    }

    private static func driver(on server: ConnectionDroppingMySQLServer) -> MySQLPluginDriver {
        MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "app",
            password: "app-password",
            database: "shop",
            ssl: SSLConfiguration(mode: .disabled)
        ))
    }
}

@Suite(.timeLimit(.minutes(1)))
struct MySQLConnectQuestionTests {
    @Test("A connection lost on a question the connect asks fails as a lost connection")
    func lostOnAQuestion() async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: MySQLCommentRules.probe)
        defer { server.close() }
        server.start()
        let driver = MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "app", password: "app-password", database: "shop",
            ssl: SSLConfiguration(mode: .disabled)
        ))

        let failure = await #expect(throws: MariaDBPluginError.self) { try await driver.connect() }
        #expect(failure.map { mysqlConnectionLossCodes.contains($0.code) } == true)
    }

    @Test("A question the server refuses doesn't fail the connect")
    func refusedQuestion() async throws {
        let server = try ConnectionDroppingMySQLServer(
            closesFirstSessionOn: "never sent", refusesAsWrite: MySQLCommentRules.probe, refusalCode: 1_064
        )
        defer { server.close() }
        server.start()
        let driver = MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "app", password: "app-password", database: "shop",
            ssl: SSLConfiguration(mode: .disabled)
        ))

        try await driver.connect()
        #expect(driver.sessionLexicalState?.determined.contains(.hashLineComments) != true)
        driver.disconnect()
    }
}

// The server takes a statement and hangs up without an answer, so the driver cannot know whether it ran.
@Suite(.timeLimit(.minutes(1)))
struct MySQLLostStatementTests {
    private static let replayEnd = "ROLLBACK AND NO CHAIN NO RELEASE"
    private static let viewRead = "SELECT * FROM orders_view"

    private final class CountingSink: PluginColumnBatchSink, @unchecked Sendable {
        private let lock = NSLock()
        private var begun = 0

        var beginCount: Int { lock.withLock { begun } }

        func begin(columns: [String], columnTypeNames: [String], columnKinds: [PluginColumnValueKind]?) {
            lock.withLock { begun += 1 }
        }

        func appendNull(column: Int) {}
        func appendText(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendBytes(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendDecimal(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendWideInt(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendBool(column: Int, _ value: Bool) {}
        func appendInt(column: Int, _ value: Int64) {}
        func appendInt32(column: Int, _ value: Int32) {}
        func appendUInt(column: Int, _ value: UInt64) {}
        func appendDouble(column: Int, _ value: Double) {}
        func appendDate(column: Int, days: Int64) {}
        func appendTimestamp(column: Int, micros: Int64) {}
        func endRow() -> Bool { true }
        func endBatch() -> Bool { true }
    }

    enum ReadPath: CaseIterable, Sendable {
        case rows
        case sink
        case readOnly

        func run(_ query: String, rowCap: Int?, on driver: MySQLPluginDriver) async throws {
            var context = PluginStatementContext()
            switch self {
            case .rows:
                _ = try await driver.executeUserQuery(query: query, rowCap: rowCap, parameters: nil, context: context)
            case .sink:
                let sink = CountingSink()
                _ = try await driver.executeUserQuery(
                    query: query, rowCap: rowCap, parameters: nil, context: context, into: sink
                )
                #expect(sink.beginCount == 1)
            case .readOnly:
                context.enforcesReadOnly = true
                _ = try await driver.executeUserQuery(query: query, rowCap: rowCap, parameters: nil, context: context)
            }
        }
    }

    @Test("A call to a stored function is sent once, and its lost connection reported", arguments: ReadPath.allCases)
    func storedFunctionIsSentOnce(path: ReadPath) async throws {
        let statement = "SELECT audit_log('x')"
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "audit_log")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(statement, rowCap: nil, on: $0) }

        #expect(failure?.code == 2_013)
        #expect(server.sessionCount == 1)
        #expect(server.queries.filter { $0.text == statement }.count == 1)
    }

    @Test("A connection lost before the statement went out still sends it", arguments: ReadPath.allCases)
    func undeliveredStatementIsSent(path: ReadPath) async throws {
        let statement = "SELECT audit_log(id) FROM orders"
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "SQL_SELECT_LIMIT")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(statement, rowCap: 100, on: $0) }

        #expect(failure == nil)
        #expect(server.sessionCount == 2)
        #expect(server.queries.filter { $0.text == statement }.map { $0.session } == [2])
        #expect(!server.queries.contains { $0.text == Self.replayEnd })
    }

    @Test("A read that may have run is sent again inside a read-only transaction", arguments: [ReadPath.rows, .sink])
    func unknownOutcomeIsReplayedReadOnly(path: ReadPath) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "orders_view")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(Self.viewRead, rowCap: nil, on: $0) }

        #expect(failure == nil)
        #expect(server.sessionCount == 2)
        #expect(server.queries.filter { $0.session == 2 }.suffix(3).map { $0.text } == [
            MySQLReadOnlyTransaction.begin, Self.viewRead, Self.replayEnd,
        ])
    }

    @Test("A write the replay was refused reports the lost connection, not the refusal", arguments: [ReadPath.rows, .sink])
    func refusedReplayReportsTheLoss(path: ReadPath) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "orders_view", refusesAsWrite: "orders_view")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(Self.viewRead, rowCap: nil, on: $0) }

        #expect(failure?.code == 2_013)
        #expect(server.sessionCount == 2)
        #expect(server.queries.last?.text == Self.replayEnd)
    }

    @Test("A server too old for a read-only transaction is not sent a read that may have run", arguments: [ReadPath.rows, .sink])
    func oldServerIsNotSentTheReadAgain(path: ReadPath) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "orders_view", banner: "5.5.62")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(Self.viewRead, rowCap: nil, on: $0) }

        #expect(failure?.code == 2_013)
        #expect(server.sessionCount == 1)
        #expect(server.queries.filter { $0.text == Self.viewRead }.count == 1)
    }

    @Test("A server too old for a read-only transaction is still sent a read that never went out", arguments: [ReadPath.rows, .sink])
    func oldServerIsSentAnUndeliveredRead(path: ReadPath) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "SQL_SELECT_LIMIT", banner: "5.5.62")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(Self.viewRead, rowCap: 100, on: $0) }

        #expect(failure == nil)
        #expect(server.queries.filter { $0.text == Self.viewRead }.map { $0.session } == [2])
        #expect(!server.queries.contains { $0.text == MySQLReadOnlyTransaction.begin })
    }

    // The write it lost closed libmariadb's socket, so the read after it fails before a byte goes out.
    @Test("A read a closed connection could not carry is sent, whatever it calls", arguments: [ReadPath.rows, .sink])
    func readAfterTheLossIsSent(path: ReadPath) async throws {
        let statement = "SELECT audit_log('x')"
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "UPDATE")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { driver in
            await #expect(throws: MariaDBPluginError.self) {
                try await path.run("UPDATE orders SET note = 'x'", rowCap: nil, on: driver)
            }
            try await path.run(statement, rowCap: nil, on: driver)
        }

        #expect(failure == nil)
        #expect(server.queries.filter { $0.text == statement }.map { $0.session } == [2])
    }

    // A stored function can write, then SIGNAL any number it likes.
    @Test("An error the server numbers like a failed send does not send the statement again", arguments: [ReadPath.rows, .sink])
    func replyNumberedAsASendFailureIsNotUndelivered(path: ReadPath) async throws {
        let statement = "SELECT audit_log('x')"
        let server = try ConnectionDroppingMySQLServer(
            closesFirstSessionOn: "nothing", refusesAsWrite: "audit_log", refusalCode: 2_006
        )
        defer { server.close() }
        let failure = try await Self.failure(on: server) { try await path.run(statement, rowCap: nil, on: $0) }

        #expect(failure != nil)
        #expect(server.sessionCount == 1)
        #expect(server.queries.filter { $0.text == statement }.count == 1)
    }

    @Test("A Stop while the replay's row cap is reset still ends its transaction", arguments: [ReadPath.rows, .sink])
    func stopDuringReplayCleanupStillRollsBack(path: ReadPath) async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "orders_view")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { driver in
            server.onQuery { session, text in
                guard session == 2, text.hasPrefix("SET"), text.hasSuffix("DEFAULT") else { return }
                try? driver.cancelQuery()
            }
            try await path.run(Self.viewRead, rowCap: 100, on: driver)
        }

        #expect(failure == nil)
        #expect(server.queries.contains { $0.session == 2 && $0.text.hasSuffix("DEFAULT") })
        #expect(server.queries.last { $0.session == 2 }?.text == Self.replayEnd)
    }

    @Test("A session whose read-only transaction could not be ended runs nothing more", arguments: ReadPath.allCases)
    func unendedTransactionDropsItsSession(path: ReadPath) async throws {
        let isReplay = path != .readOnly
        let server = try ConnectionDroppingMySQLServer(
            closesFirstSessionOn: isReplay ? "orders_view" : "nothing", refusesAsWrite: "ROLLBACK"
        )
        defer { server.close() }
        let failure = try await Self.failure(on: server) { driver in
            try await path.run(Self.viewRead, rowCap: nil, on: driver)
            try await ReadPath.rows.run("UPDATE orders SET note = 'x'", rowCap: nil, on: driver)
        }

        #expect(failure == nil)
        #expect(server.queries.last?.text == "UPDATE orders SET note = 'x'")
        #expect(server.queries.last?.session == (isReplay ? 3 : 2))
    }

    @Test("A session that held something is not replaced in silence when its transaction could not be ended")
    func unendedTransactionReportsWhatWasHeld() async throws {
        let server = try ConnectionDroppingMySQLServer(closesFirstSessionOn: "nothing", refusesAsWrite: "ROLLBACK")
        defer { server.close() }
        let failure = try await Self.failure(on: server) { driver in
            try await ReadPath.rows.run("SET @tenant = 42", rowCap: nil, on: driver)
            try await ReadPath.readOnly.run(Self.viewRead, rowCap: nil, on: driver)
            try await ReadPath.rows.run("SELECT id FROM orders", rowCap: nil, on: driver)
        }

        #expect(failure?.code == 2_006)
        #expect(server.sessionCount == 1)
    }

    private static func failure(
        on server: ConnectionDroppingMySQLServer,
        _ body: (MySQLPluginDriver) async throws -> Void
    ) async throws -> MariaDBPluginError? {
        server.start()
        let driver = MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "app",
            password: "app-password",
            database: "shop",
            ssl: SSLConfiguration(mode: .disabled)
        ))
        try await driver.connect()
        defer { driver.disconnect() }
        do {
            try await body(driver)
            return nil
        } catch let error as MariaDBPluginError {
            return error
        }
    }
}

// The three reads SchemaService.runLoad starts together.
enum SchemaLoadRead: CaseIterable, Sendable {
    case tables
    case routines
    case triggers

    // Named by this read's catalog statement and no other's.
    var catalogTable: String {
        switch self {
        case .tables: "information_schema.TABLES"
        case .routines: "information_schema.ROUTINES"
        case .triggers: "information_schema.TRIGGERS"
        }
    }

    func start(on driver: MySQLPluginDriver) -> Task<Int, Error> {
        switch self {
        case .tables: Task.detached { try await driver.fetchTables(schema: nil).count }
        case .routines: Task.detached { try await driver.fetchRoutines(schema: nil).count }
        case .triggers: Task.detached { try await driver.fetchAllTriggers(schema: nil).count }
        }
    }
}

// Signs in any login without TLS and answers OK to every command, in a transaction after BEGIN, a thread per session. Only the first session is cut
// off, unanswered, at a query whose text contains `word`, or is `word` with `matchesWholeQuery`; with `holdsTheCut` it stays open on that query until
// `dropTheCut()`. Each session after it waits for `admitTheReplacement()` or is hung up on, as `replacements` says, and
// refuses a query whose text contains `refusesAsWrite` with `refusalCode`, a write in a read-only transaction unless told.
final class ConnectionDroppingMySQLServer: @unchecked Sendable {
    struct SetupFailure: Error {}

    enum Replacement {
        case held
        case refused
    }

    private static let okPacket: [UInt8] = [0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00]
    private static let inTransactionPacket: [UInt8] = [0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00]
    private static let queryCommand: UInt8 = 0x03
    private static let quitCommand: UInt8 = 0x01

    let port: Int
    private let listener: Int32
    private let word: String
    private let matchesWholeQuery: Bool
    private let holdsTheCut: Bool
    private let replacements: [Replacement]
    private let refusedWord: String?
    private let refusalCode: UInt16
    private let banner: String
    private let cutRelease = DispatchSemaphore(value: 0)
    private let replacementRelease = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var sessions = 0
    private var isClosed = false
    private var holding = false
    private var received: [(session: Int, text: String)] = []
    private var queryHook: (@Sendable (Int, String) -> Void)?

    var sessionCount: Int { lock.withLock { sessions } }

    var queries: [(session: Int, text: String)] { lock.withLock { received } }

    var isHoldingTheCut: Bool { lock.withLock { holding } }

    init(
        closesFirstSessionOn word: String,
        matchesWholeQuery: Bool = false,
        holdsTheCut: Bool = false,
        replacements: [Replacement] = [],
        refusesAsWrite refusedWord: String? = nil,
        refusalCode: UInt16 = 1_792,
        banner: String = "8.0.36"
    ) throws {
        self.word = word
        self.matchesWholeQuery = matchesWholeQuery
        self.holdsTheCut = holdsTheCut
        self.replacements = replacements
        self.refusedWord = refusedWord
        self.refusalCode = refusalCode
        self.banner = banner
        let socketFD = socket(AF_INET, SOCK_STREAM, 0)
        guard socketFD >= 0 else { throw SetupFailure() }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(socketFD, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        var boundAddress = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &boundAddress) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(socketFD, $0, &length) }
        }
        guard bound == 0, Darwin.listen(socketFD, 8) == 0, named == 0 else {
            Darwin.close(socketFD)
            throw SetupFailure()
        }
        listener = socketFD
        port = Int(boundAddress.sin_port.bigEndian)
    }

    // Called before the query is answered.
    func onQuery(_ hook: @escaping @Sendable (_ session: Int, _ text: String) -> Void) {
        lock.withLock { queryHook = hook }
    }

    func close() {
        lock.withLock { isClosed = true }
        cutRelease.signal()
        replacementRelease.signal()
    }

    func dropTheCut() {
        cutRelease.signal()
    }

    func admitTheReplacement() {
        replacementRelease.signal()
    }

    func start() {
        Thread.detachNewThread { [self] in
            defer { Darwin.close(listener) }
            while !lock.withLock({ isClosed }) {
                var pollFD = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
                guard poll(&pollFD, 1, 50) > 0 else { continue }
                let client = accept(listener, nil, nil)
                guard client >= 0 else { return }
                let ordinal = lock.withLock { () -> Int in
                    sessions += 1
                    return sessions
                }
                Thread.detachNewThread { [self] in serve(client, ordinal: ordinal) }
            }
        }
    }

    private func serve(_ client: Int32, ordinal: Int) {
        let dropsOnWord = ordinal == 1
        defer { Darwin.close(client) }
        var noSignal: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))
        if !dropsOnWord, replacements.indices.contains(ordinal - 2) {
            switch replacements[ordinal - 2] {
            case .held: replacementRelease.wait()
            case .refused: return
            }
        }
        guard send(handshake, sequence: 0, to: client), let login = readPacket(client),
              send(Self.okPacket, sequence: login.sequence &+ 1, to: client)
        else { return }
        while let command = readPacket(client), command.payload.first != Self.quitCommand {
            let text = String(decoding: command.payload.dropFirst(), as: UTF8.self)
            if command.payload.first == Self.queryCommand {
                let hook = lock.withLock {
                    received.append((ordinal, text))
                    return queryHook
                }
                hook?(ordinal, text)
            }
            let matches = matchesWholeQuery ? text == word : text.contains(word)
            if dropsOnWord, command.payload.first == Self.queryCommand, matches {
                guard holdsTheCut else { return }
                lock.withLock { holding = true }
                cutRelease.wait()
                return
            }
            let reply = if let refusedWord, text.contains(refusedWord) {
                refusalPacket
            } else {
                text == "BEGIN" ? Self.inTransactionPacket : Self.okPacket
            }
            guard send(reply, sequence: command.sequence &+ 1, to: client) else { return }
        }
    }

    private var refusalPacket: [UInt8] {
        [0xFF, UInt8(refusalCode & 0xFF), UInt8(refusalCode >> 8)] + Array("#25006READ ONLY".utf8)
    }

    private var handshake: [UInt8] {
        // protocol 4.1, secure connection, plugin auth; no CLIENT_SSL
        let capabilities: UInt32 = 0x1 | 0x8 | 0x200 | 0x2000 | 0x8000 | 0x2_0000 | 0x8_0000
        var payload: [UInt8] = [10] + Array(banner.utf8) + [0] + [1, 0, 0, 0] + Array("abcdefgh".utf8) + [0]
        payload += [UInt8(capabilities & 0xFF), UInt8((capabilities >> 8) & 0xFF), 45, 0x02, 0x00]
        payload += [UInt8((capabilities >> 16) & 0xFF), UInt8((capabilities >> 24) & 0xFF), 21]
        payload += [UInt8](repeating: 0, count: 10) + Array("ijklmnopqrst".utf8) + [0]
        payload += Array("mysql_native_password".utf8) + [0]
        return payload
    }

    private func send(_ payload: [UInt8], sequence: UInt8, to socket: Int32) -> Bool {
        let length = payload.count
        let bytes = [UInt8(length & 0xFF), UInt8((length >> 8) & 0xFF), UInt8((length >> 16) & 0xFF), sequence] + payload
        return bytes.withUnsafeBytes { Darwin.send(socket, $0.baseAddress, $0.count, 0) } == bytes.count
    }

    private func readPacket(_ socket: Int32) -> (sequence: UInt8, payload: [UInt8])? {
        guard let header = receive(4, from: socket) else { return nil }
        let length = Int(header[0]) | Int(header[1]) << 8 | Int(header[2]) << 16
        guard let payload = length == 0 ? [] : receive(length, from: socket) else { return nil }
        return (header[3], payload)
    }

    private func receive(_ count: Int, from socket: Int32) -> [UInt8]? {
        var bytes: [UInt8] = []
        while bytes.count < count {
            var chunk = [UInt8](repeating: 0, count: count - bytes.count)
            let received = recv(socket, &chunk, chunk.count, 0)
            guard received > 0 else { return nil }
            bytes += chunk.prefix(received)
        }
        return bytes
    }
}
