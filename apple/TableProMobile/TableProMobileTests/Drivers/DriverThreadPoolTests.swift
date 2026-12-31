import Darwin
import Foundation
import os
import TableProDatabase
@testable import TableProMobile
import Testing

// More sessions than Swift's pool has threads each wait on a statement at the same time. The servers answer none of them
// until every one has arrived, so a driver that waits on a pool thread never gets the last statements sent.
@Suite(.serialized, .timeLimit(.minutes(1)))
struct DriverThreadPoolTests {
    enum Engine: String, CaseIterable {
        case mysql, postgresql, redis
    }

    private static let held = "BLPOP jobs 0"
    private static let patience = Duration.seconds(20)

    @Test("Statements waiting on their servers leave Swift's threads free", arguments: Engine.allCases)
    func waitingStatementsLeaveThePoolFree(_ engine: Engine) async throws {
        let count = ProcessInfo.processInfo.activeProcessorCount + 2
        let gate = StatementGate(expected: count)
        let arrived = try await withThrowingTaskGroup(of: Void.self) { group in
            for _ in 0..<count {
                group.addTask { try await Self.runHeldStatement(on: engine, gate: gate) }
            }
            let arrived = await gate.openOnceAllArrive(within: Self.patience)
            try await group.waitForAll()
            return arrived
        }
        #expect(arrived == count)
    }

    private static func runHeldStatement(on engine: Engine, gate: StatementGate) async throws {
        let onStatement: @Sendable (String) -> Void = { if $0 == held { gate.hold() } }
        switch engine {
        case .mysql:
            let server = try FakeMySQLServer(identity: nil, onStatement: onStatement)
            defer { server.close() }
            async let session = server.serveOneSession()
            try await run(MySQLDriver(host: "127.0.0.1", port: server.port, user: "app", password: "", database: ""))
            _ = await session
        case .postgresql:
            let server = try FakePostgreSQLServer(onStatement: onStatement)
            defer { server.close() }
            async let session = server.serveOneSession()
            try await run(PostgreSQLDriver(host: "127.0.0.1", port: server.port, user: "app", password: "", database: "app"))
            _ = await session
        case .redis:
            let server = try FakeRedisServer(onStatement: onStatement)
            defer { server.close() }
            async let session: Void = server.serveOneSession()
            try await run(RedisDriver(host: "127.0.0.1", port: server.port, password: nil))
            await session
        }
    }

    private static func run(_ driver: any DatabaseDriver) async throws {
        try await driver.connect()
        _ = try await driver.execute(query: held)
        try await driver.disconnect()
    }
}

// Waits on dispatch queues only: the pool may be the thing that is full.
private final class StatementGate: Sendable {
    private let expected: Int
    private let arrived = OSAllocatedUnfairLock(initialState: 0)
    private let allArrived = DispatchSemaphore(value: 0)
    private let opened = DispatchGroup()

    init(expected: Int) {
        self.expected = expected
        opened.enter()
    }

    func hold() {
        let count = arrived.withLock { count in
            count += 1
            return count
        }
        if count == expected { allArrived.signal() }
        opened.wait()
    }

    func openOnceAllArrive(within limit: Duration) async -> Int {
        await withCheckedContinuation { continuation in
            DispatchQueue(label: "com.TablePro.tests.statement-gate").async {
                _ = self.allArrived.wait(timeout: .now() + .seconds(Int(limit.components.seconds)))
                let count = self.arrived.withLock { $0 }
                self.opened.leave()
                continuation.resume(returning: count)
            }
        }
    }
}

// A loopback Redis server for one session: PONG to a PING, nil to anything else.
private final class FakeRedisServer: Sendable {
    struct SetupFailure: Error {}

    let port: Int
    private let listener: Int32
    private let onStatement: @Sendable (String) -> Void

    init(onStatement: @escaping @Sendable (String) -> Void) throws {
        self.onStatement = onStatement
        let socketFD = socket(AF_INET, SOCK_STREAM, 0)
        guard socketFD >= 0 else { throw SetupFailure() }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let listening = withUnsafeMutablePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(socketFD, $0, length) == 0 && listen(socketFD, 1) == 0 && getsockname(socketFD, $0, &length) == 0
            }
        }
        guard listening else {
            Darwin.close(socketFD)
            throw SetupFailure()
        }
        listener = socketFD
        port = Int(address.sin_port.bigEndian)
    }

    func close() {
        Darwin.close(listener)
    }

    func serveOneSession() async {
        await withCheckedContinuation { continuation in
            DispatchQueue(label: "com.TablePro.tests.fake-redis").async {
                self.runSession()
                continuation.resume()
            }
        }
    }

    private func runSession() {
        var waiting = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
        guard poll(&waiting, 1, 20_000) > 0 else { return }
        let client = accept(listener, nil, nil)
        guard client >= 0 else { return }
        defer { Darwin.close(client) }
        var noSignal: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))

        var received = ""
        while let command = nextCommand(from: client, buffer: &received) {
            onStatement(command)
            let reply = Array((command == "PING" ? "+PONG\r\n" : "$-1\r\n").utf8)
            guard Darwin.send(client, reply, reply.count, 0) == reply.count else { return }
        }
    }

    // `*2\r\n$4\r\nINFO\r\n$6\r\nserver\r\n` reads as `INFO server`.
    private func nextCommand(from client: Int32, buffer: inout String) -> String? {
        while true {
            let lines = buffer.components(separatedBy: "\r\n")
            if let count = Int(lines[0].dropFirst()), lines.count > 1 + count * 2 {
                buffer = lines[(1 + count * 2)...].joined(separator: "\r\n")
                return (0..<count).map { lines[2 + $0 * 2] }.joined(separator: " ")
            }
            var chunk = [UInt8](repeating: 0, count: 1_024)
            let size = recv(client, &chunk, chunk.count, 0)
            guard size > 0 else { return nil }
            buffer += String(decoding: chunk.prefix(size), as: UTF8.self)
        }
    }
}
