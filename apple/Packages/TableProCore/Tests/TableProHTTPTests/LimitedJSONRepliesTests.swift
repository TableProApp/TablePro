import Foundation
import TableProHTTP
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

    private final class Adopting: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        let gate = RequestStartGate()

        func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
            gate.adopt(task)
        }
    }

    private static func read(
        from loader: URLProtocol.Type,
        byteLimit: Int
    ) async throws -> (LimitedJSONReply, URLResponse) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [loader]
        let request = URLRequest(url: try #require(URL(string: "https://replies.invalid/")))
        let delegate = Adopting()
        let limit = JSONReplyLimit(rowArrays: [[.member("rows")]], rowCap: nil, byteLimit: byteLimit) { _ in 10 }
        return try await URLSession(configuration: configuration).limitedJSONReply(
            for: request, delegate: delegate, startGate: delegate.gate, limit: limit
        )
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

    @Test("A cancelled read ends instead of reading on", .timeLimit(.minutes(1)))
    func cancelled() async throws {
        let reading = Task { try await Self.read(from: EndlessRows.self, byteLimit: .max) }
        reading.cancel()
        await #expect(throws: (any Error).self) { try await reading.value }
    }

    @Test("A refusal is read whole, whatever it looks like")
    func refusalIsWhole() async throws {
        let (reply, response) = try await Self.read(from: Refusal.self, byteLimit: 5)
        #expect((response as? HTTPURLResponse)?.statusCode == 400)
        #expect(!reply.isCut)
        #expect(String(data: reply.body, encoding: .utf8) == Refusal.body)
    }
}
