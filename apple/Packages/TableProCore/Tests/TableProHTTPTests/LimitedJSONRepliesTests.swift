import Foundation
import TableProHTTP
import TableProTestSupport
import TableProWireIO
import Testing

struct LimitedJSONRepliesTests {
    // Without a type the loader holds the first bytes back to guess one.
    private static let json = ["Content-Type": "application/json"]

    // Sends rows until it is told to stop, so a read that waits for the end of the reply never returns.
    private final class EndlessRows: URLProtocol, @unchecked Sendable {
        private let lock = NSLock()
        private var isStopped = false

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            guard let url = request.url,
                  let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: json)
            else { return }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(#"{"rows":["#.utf8))
            sendNext()
        }

        override func stopLoading() {
            lock.withLock { isStopped = true }
        }

        private func sendNext() {
            DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(1)) { [self] in
                guard !lock.withLock({ isStopped }) else { return }
                client?.urlProtocol(self, didLoad: Data(String(repeating: #"{"a":"xxxxxxxxxx"},"#, count: 200).utf8))
                sendNext()
            }
        }
    }

    // Sends three rows and then nothing, without ending the reply.
    private final class PausedRows: URLProtocol, @unchecked Sendable {
        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            guard let url = request.url,
                  let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: json)
            else { return }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(#"{"rows":[1,2,3,"#.utf8))
        }

        override func stopLoading() {}
    }

    private final class Refusal: URLProtocol, @unchecked Sendable {
        static let body = #"{"rows":[1,2,3],"error":"no"}"#

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            guard let url = request.url,
                  let response = HTTPURLResponse(url: url, statusCode: 400, httpVersion: nil, headerFields: json)
            else { return }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(Self.body.utf8))
            client?.urlProtocolDidFinishLoading(self)
        }

        override func stopLoading() {}
    }

    // Cancels its task as a Stop does, while the request is being made.
    private final class CancelsAtOnce: NSObject, URLSessionTaskDelegate, Sendable {
        func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
            task.cancel()
            // Long enough for the task's end to be reported before the request is out of its maker's hands.
            Thread.sleep(forTimeInterval: 0.02)
        }
    }

    private static func read(
        from loader: URLProtocol.Type,
        byteLimit: Int,
        delegate: any URLSessionTaskDelegate = SameOriginRedirects.shared
    ) async throws -> (LimitedJSONReply, URLResponse) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [loader]
        let request = URLRequest(url: try #require(URL(string: "https://replies.invalid/")))
        let limit = JSONReplyLimit(rowArrays: [[.member("rows")]], rowCap: nil, byteLimit: byteLimit) { _ in 10 }
        return try await URLSession(configuration: configuration).limitedJSONReply(
            for: request, delegate: delegate, limit: limit
        )
    }

    // A time limit can't end a test whose read never returns, so the wait itself is bounded.
    private static func failure(
        of read: @escaping @Sendable () async throws -> (LimitedJSONReply, URLResponse)
    ) async -> (any Error)? {
        await BoundedCall.result {
            do {
                _ = try await read()
                return nil
            } catch {
                return error
            }
        } ?? nil
    }

    @Test("A read stops at its limit without waiting for the reply to end", .timeLimit(.minutes(1)))
    func stopsEarly() async throws {
        let (reply, _) = try await Self.read(from: EndlessRows.self, byteLimit: 25)
        #expect(reply.isCut)
        #expect(reply.rows == 3)
        let json = try JSONSerialization.jsonObject(with: reply.body) as? [String: [[String: String]]]
        #expect(json?["rows"]?.count == 3)
    }

    @Test("A server that pauses after the last row needed is not waited for", .timeLimit(.minutes(1)))
    func pausedServer() async throws {
        let (reply, _) = try await Self.read(from: PausedRows.self, byteLimit: 25)
        #expect(String(data: reply.body, encoding: .utf8) == #"{"rows":[1,2,3]}"#)
    }

    @Test("A cancelled read ends instead of reading on")
    func cancelled() async throws {
        let reading = Task { try await Self.read(from: EndlessRows.self, byteLimit: .max) }
        reading.cancel()
        let failure = await Self.failure { try await reading.value }
        #expect((failure as? URLError)?.code == .cancelled)
    }

    @Test("A Stop that lands while the request is being made ends the read")
    func cancelledWhileMade() async throws {
        let failure = await Self.failure {
            try await Self.read(from: EndlessRows.self, byteLimit: .max, delegate: CancelsAtOnce())
        }
        #expect((failure as? URLError)?.code == .cancelled)
    }

    @Test("A read cancelled before it was made sends nothing")
    func cancelledBefore() async throws {
        let server = try LoopbackHTTPResponder { _ in LoopbackResponse(status: 200, body: #"{"rows":[]}"#) }
        try await server.start()
        defer { server.stop() }
        let request = URLRequest(url: server.url("/rows"))
        let limit = JSONReplyLimit(rowArrays: [[.member("rows")]], rowCap: nil, byteLimit: 25) { _ in 10 }
        let reading = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await URLSession(configuration: .ephemeral).limitedJSONReply(
                for: request, delegate: SameOriginRedirects.shared, limit: limit
            )
        }
        let failure = await Self.failure { try await reading.value }
        #expect((failure as? URLError)?.code == .cancelled)
        #expect(server.requests.isEmpty)
    }

    @Test("The caller's delegate still decides on a redirect")
    func delegateAnswersRedirects() async throws {
        let other = try LoopbackHTTPResponder { _ in LoopbackResponse(status: 200, body: #"{"rows":[1]}"#) }
        try await other.start()
        defer { other.stop() }
        let location = other.url("/rows").absoluteString
        let server = try LoopbackHTTPResponder { _ in LoopbackResponse(status: 307, headers: ["Location": location]) }
        try await server.start()
        defer { server.stop() }
        let limit = JSONReplyLimit(rowArrays: [[.member("rows")]], rowCap: nil, byteLimit: 25) { _ in 10 }

        let (_, response) = try await URLSession(configuration: .ephemeral).limitedJSONReply(
            for: URLRequest(url: server.url("/rows")), delegate: SameOriginRedirects.shared, limit: limit
        )
        #expect((response as? HTTPURLResponse)?.statusCode == 307)
        #expect(other.requests.isEmpty)
    }

    private final class Count: @unchecked Sendable {
        private let lock = NSLock()
        private var stored = 0
        var value: Int {
            get { lock.withLock { stored } }
            set { lock.withLock { stored = newValue } }
        }
    }

    @Test("A download waits while its rows are measured instead of piling up")
    func waitsForTheReader() async throws {
        let server = try LargeAnswerServer(chunkCount: 400, start: #"{"rows":[1,""#)
        try await server.start()
        defer { server.stop() }
        let written = Count()
        let limit = JSONReplyLimit(rowArrays: [[.member("rows")]], rowCap: nil, byteLimit: .max) { _ in
            if written.value == 0 {
                Thread.sleep(forTimeInterval: 1)
                written.value = server.writtenByteCount
            }
            return 1
        }
        let request = URLRequest(url: try #require(URL(string: "http://127.0.0.1:\(server.port)/")))

        let (reply, _) = try await URLSession(configuration: .ephemeral).limitedJSONReply(
            for: request, delegate: SameOriginRedirects.shared, limit: limit
        )
        #expect(reply.body.count == server.byteCount)
        #expect(written.value > 0)
        #expect(written.value < server.byteCount / 4)
    }

    @Test("A refusal is read whole, whatever it looks like")
    func refusalIsWhole() async throws {
        let (reply, response) = try await Self.read(from: Refusal.self, byteLimit: 5)
        #expect((response as? HTTPURLResponse)?.statusCode == 400)
        #expect(!reply.isCut)
        #expect(String(data: reply.body, encoding: .utf8) == Refusal.body)
    }
}
