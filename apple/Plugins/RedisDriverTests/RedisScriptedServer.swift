//
//  RedisScriptedServer.swift
//  RedisDriverTests
//

import Darwin
import Foundation

// A loopback Redis server for plaintext sessions, taken one after another. It reads each command as a RESP array,
// records it, runs `onCommand` and asks `answer` before it answers, and answers INFO as a standalone server does and
// every other command with +OK. `answer` can send a reply of its own, or hang up, which drops the session without one.
final class RedisScriptedServer: @unchecked Sendable {
    struct SetupFailure: Error {}

    enum Answer {
        case reply
        case send(String)
        case hangUp
    }

    private static let serverInfo = "# Server\r\nredis_version:7.2.4\r\nredis_mode:standalone\r\n"

    let port: Int
    private let listener: Int32
    private let onCommand: @Sendable ([String]) -> Void
    private let answer: @Sendable (_ session: Int, _ command: [String]) -> Answer
    private let lock = NSLock()
    private var received: [(session: Int, command: [String])] = []
    private var isClosed = false

    var commands: [[String]] {
        lock.withLock { received.map(\.command) }
    }

    func commands(inSession session: Int) -> [[String]] {
        lock.withLock { received.filter { $0.session == session }.map(\.command) }
    }

    init(
        onCommand: @escaping @Sendable ([String]) -> Void = { _ in },
        answer: @escaping @Sendable (_ session: Int, _ command: [String]) -> Answer = { _, _ in .reply }
    ) throws {
        // As the app does at launch: these tests run without it.
        signal(SIGPIPE, SIG_IGN)
        self.onCommand = onCommand
        self.answer = answer
        let socketFD = socket(AF_INET, SOCK_STREAM, 0)
        guard socketFD >= 0 else { throw SetupFailure() }
        var option: Int32 = 1
        setsockopt(socketFD, SOL_SOCKET, SO_REUSEADDR, &option, socklen_t(MemoryLayout<Int32>.size))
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
        guard bound == 0, Darwin.listen(socketFD, 4) == 0, named == 0 else {
            Darwin.close(socketFD)
            throw SetupFailure()
        }
        listener = socketFD
        port = Int(boundAddress.sin_port.bigEndian)
    }

    func start() {
        DispatchQueue(label: "com.TablePro.tests.scripted-redis").async { self.runSessions() }
    }

    // The serving loop closes the listener itself: closed here, its descriptor could go to the next test's server while
    // the loop still polls it, and the loop would take that server's connections.
    func close() {
        lock.withLock { isClosed = true }
    }

    private func runSessions() {
        defer { Darwin.close(listener) }
        var session = 0
        while !lock.withLock({ isClosed }) {
            var pollFD = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
            guard poll(&pollFD, 1, 10_000) > 0, pollFD.revents & Int16(POLLIN) != 0 else { return }
            let client = accept(listener, nil, nil)
            guard client >= 0 else { return }
            run(session, on: client)
            Darwin.close(client)
            session += 1
        }
    }

    private func run(_ session: Int, on client: Int32) {
        var noSignal: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))

        var reader = Reader(socket: client)
        while let command = reader.command() {
            lock.withLock { received.append((session, command)) }
            onCommand(command)
            let reply: String
            switch answer(session, command) {
            case .hangUp: return
            case .send(let text): reply = text
            case .reply: reply = Self.standardReply(to: command)
            }
            let bytes = Array(reply.utf8)
            let sent = bytes.withUnsafeBytes { Darwin.send(client, $0.baseAddress, $0.count, 0) }
            guard sent == bytes.count else { return }
        }
    }

    private static func standardReply(to command: [String]) -> String {
        guard command.first?.uppercased() == "INFO" else { return "+OK\r\n" }
        return "$\(serverInfo.utf8.count)\r\n\(serverInfo)\r\n"
    }

    private struct Reader {
        let socket: Int32
        private var buffer: [UInt8] = []

        init(socket: Int32) {
            self.socket = socket
        }

        mutating func command() -> [String]? {
            guard let header = line(), header.first == "*", let count = Int(header.dropFirst()) else { return nil }
            var arguments: [String] = []
            for _ in 0..<count {
                guard let size = line(), size.first == "$", let length = Int(size.dropFirst()),
                      let bytes = take(length + 2)
                else { return nil }
                arguments.append(String(decoding: bytes.prefix(length), as: UTF8.self))
            }
            return arguments
        }

        private mutating func line() -> String? {
            while true {
                if let end = buffer.indices.dropLast().first(where: { buffer[$0] == 13 && buffer[$0 + 1] == 10 }) {
                    let text = String(decoding: buffer[..<end], as: UTF8.self)
                    buffer.removeFirst(end + 2)
                    return text
                }
                guard fill() else { return nil }
            }
        }

        private mutating func take(_ count: Int) -> [UInt8]? {
            while buffer.count < count {
                guard fill() else { return nil }
            }
            let bytes = Array(buffer.prefix(count))
            buffer.removeFirst(count)
            return bytes
        }

        private mutating func fill() -> Bool {
            var pollFD = pollfd(fd: socket, events: Int16(POLLIN), revents: 0)
            guard poll(&pollFD, 1, 10_000) > 0 else { return false }
            var chunk = [UInt8](repeating: 0, count: 4_096)
            let received = recv(socket, &chunk, chunk.count, 0)
            guard received > 0 else { return false }
            buffer += chunk.prefix(received)
            return true
        }
    }
}
