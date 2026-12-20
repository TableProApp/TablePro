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
        let driver = MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "app",
            password: "app-password",
            database: "shop",
            ssl: SSLConfiguration(mode: .disabled)
        ))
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
        let driver = MySQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "app",
            password: "app-password",
            database: "shop",
            ssl: SSLConfiguration(mode: .disabled)
        ))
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

// Signs in any login without TLS and answers OK to every command, a thread per session. Only the first session is cut
// off, unanswered, at a query whose text contains `word`; with `holdsTheCut` it stays open on that query until
// `dropTheCut()`.
final class ConnectionDroppingMySQLServer: @unchecked Sendable {
    struct SetupFailure: Error {}

    private static let okPacket: [UInt8] = [0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00]
    private static let queryCommand: UInt8 = 0x03
    private static let quitCommand: UInt8 = 0x01

    let port: Int
    private let listener: Int32
    private let word: String
    private let holdsTheCut: Bool
    private let cutRelease = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var sessions = 0
    private var isClosed = false
    private var holding = false

    var sessionCount: Int { lock.withLock { sessions } }

    var isHoldingTheCut: Bool { lock.withLock { holding } }

    init(closesFirstSessionOn word: String, holdsTheCut: Bool = false) throws {
        self.word = word
        self.holdsTheCut = holdsTheCut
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

    func close() {
        lock.withLock { isClosed = true }
        cutRelease.signal()
    }

    func dropTheCut() {
        cutRelease.signal()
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
                Thread.detachNewThread { [self] in serve(client, dropsOnWord: ordinal == 1) }
            }
        }
    }

    private func serve(_ client: Int32, dropsOnWord: Bool) {
        defer { Darwin.close(client) }
        var noSignal: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))
        guard send(handshake, sequence: 0, to: client), let login = readPacket(client),
              send(Self.okPacket, sequence: login.sequence &+ 1, to: client)
        else { return }
        while let command = readPacket(client), command.payload.first != Self.quitCommand {
            let text = String(decoding: command.payload.dropFirst(), as: UTF8.self)
            if dropsOnWord, command.payload.first == Self.queryCommand, text.contains(word) {
                guard holdsTheCut else { return }
                lock.withLock { holding = true }
                cutRelease.wait()
                return
            }
            guard send(Self.okPacket, sequence: command.sequence &+ 1, to: client) else { return }
        }
    }

    private var handshake: [UInt8] {
        // protocol 4.1, secure connection, plugin auth; no CLIENT_SSL
        let capabilities: UInt32 = 0x1 | 0x8 | 0x200 | 0x2000 | 0x8000 | 0x2_0000 | 0x8_0000
        var payload: [UInt8] = [10] + Array("8.0.36".utf8) + [0] + [1, 0, 0, 0] + Array("abcdefgh".utf8) + [0]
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
