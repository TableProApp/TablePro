import Foundation
import Network
import Security

// Answers a request on 127.0.0.1 with one chunked body, no faster than the client takes it.
public final class LargeAnswerServer: @unchecked Sendable {
    private let listener: NWListener
    private let chunkCount: Int
    private let givesUpAfter: Duration?
    private let stallsAfterChunks: Int?
    private let answersOnlyTheFirstRequest: Bool
    private let preamble: Data
    private let chunk: Data
    private let lock = NSLock()
    private var written = 0
    private var dropped = 0
    private var hasGivenUp = false
    private var requests = 0
    private var unfinished: Set<ObjectIdentifier> = []

    public let byteCount: Int
    // What the system took from the server so far, and the connections that ended before their answer did.
    public var writtenByteCount: Int { lock.withLock { written } }
    public var droppedConnectionCount: Int { lock.withLock { dropped } }
    public var gaveUp: Bool { lock.withLock { hasGivenUp } }

    // `givesUpAfter` is how long one write may wait before the server drops the connection, as ClickHouse's
    // http_send_timeout does. After `stallsAfterChunks` the server says nothing more and keeps the connection open.
    public init(
        chunkCount: Int,
        givesUpAfter: Duration? = nil,
        stallsAfterChunks: Int? = nil,
        answersOnlyTheFirstRequest: Bool = false,
        status: Int = 200,
        start: String = "",
        chunk: String = String(repeating: "x", count: 262_144),
        identity: SecIdentity? = nil
    ) throws {
        let parameters: NWParameters
        if let identity, let local = sec_identity_create(identity) {
            let options = NWProtocolTLS.Options()
            sec_protocol_options_set_local_identity(options.securityProtocolOptions, local)
            parameters = NWParameters(tls: options)
        } else {
            parameters = .tcp
        }
        parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
        listener = try NWListener(using: parameters)
        self.chunkCount = chunkCount
        self.givesUpAfter = givesUpAfter
        self.stallsAfterChunks = stallsAfterChunks
        self.answersOnlyTheFirstRequest = answersOnlyTheFirstRequest
        self.chunk = Self.encoded(chunk)
        preamble = Data("HTTP/1.1 \(status) Status\r\nTransfer-Encoding: chunked\r\n\r\n".utf8) + Self.encoded(start)
        byteCount = start.utf8.count + chunkCount * chunk.utf8.count
    }

    private static func encoded(_ text: String) -> Data {
        guard !text.isEmpty else { return Data() }
        return Data("\(String(text.utf8.count, radix: 16))\r\n\(text)\r\n".utf8)
    }

    public var port: Int { Int(listener.port?.rawValue ?? 0) }

    public func start() async throws {
        let (states, continuation) = AsyncStream<NWListener.State>.makeStream()
        listener.stateUpdateHandler = { continuation.yield($0) }
        listener.newConnectionHandler = { [self] in serve($0) }
        listener.start(queue: .global(qos: .userInitiated))
        for await state in states {
            switch state {
            case .ready: return
            case .failed(let error): throw error
            default: continue
            }
        }
    }

    public func stop() {
        listener.cancel()
    }

    private func serve(_ connection: NWConnection) {
        connection.start(queue: DispatchQueue(label: "LargeAnswerServer.connection"))
        awaitRequest(on: connection, head: Data())
    }

    private func awaitRequest(on connection: NWConnection, head: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [self] data, _, isComplete, error in
            let head = head + (data ?? Data())
            if head.range(of: Data("\r\n\r\n".utf8)) != nil {
                let isFirst = lock.withLock {
                    requests += 1
                    return requests == 1
                }
                guard isFirst || !answersOnlyTheFirstRequest else {
                    let empty = Data("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8)
                    connection.send(content: empty, completion: .contentProcessed { _ in connection.cancel() })
                    return
                }
                lock.withLock { _ = unfinished.insert(ObjectIdentifier(connection)) }
                watchForTheEnd(of: connection)
                write(preamble, then: 0, to: connection)
            } else if isComplete || error != nil {
                connection.cancel()
            } else {
                awaitRequest(on: connection, head: head)
            }
        }
    }

    // A send that waits for the client isn't always completed when the client closes the connection, a receive is.
    private func watchForTheEnd(of connection: NWConnection) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [self] _, _, isComplete, error in
            guard isComplete || error != nil else { return watchForTheEnd(of: connection) }
            lock.withLock {
                if unfinished.remove(ObjectIdentifier(connection)) != nil { dropped += 1 }
            }
            connection.cancel()
        }
    }

    private func write(_ data: Data, then index: Int, to connection: NWConnection) {
        let timer = Task { [self] in
            guard let givesUpAfter else { return }
            try await Task.sleep(for: givesUpAfter)
            connection.forceCancel()
            lock.withLock { hasGivenUp = true }
        }
        connection.send(content: data, completion: .contentProcessed { [self] error in
            timer.cancel()
            lock.withLock {
                if error == nil { written += data.count }
            }
            guard error == nil, index != stallsAfterChunks else { return }
            if index < chunkCount {
                write(chunk, then: index + 1, to: connection)
            } else {
                lock.withLock { _ = unfinished.remove(ObjectIdentifier(connection)) }
                connection.send(content: Data("0\r\n\r\n".utf8), completion: .contentProcessed { _ in })
            }
        })
    }
}
