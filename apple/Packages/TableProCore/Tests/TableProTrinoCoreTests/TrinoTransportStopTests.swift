import Foundation
@testable import TableProTrinoCore
import Testing

// A request made from a task a Stop already cancelled must never reach the server, while the DELETE that ends a
// stopped statement always does.
@Suite(.timeLimit(.minutes(1)))
struct TrinoTransportStopTests {
    // Answers a statement with a next page, holds that page until it is cancelled, and records each request per host.
    private final class Coordinator: URLProtocol, @unchecked Sendable {
        private static let lock = NSLock()
        nonisolated(unsafe) private static var started: [String: [String]] = [:]
        nonisolated(unsafe) private static var watchers: [String: AsyncStream<String>.Continuation] = [:]

        static func methods(sentTo host: String) -> [String] {
            lock.withLock { started[host, default: []] }
        }

        static func watch(_ host: String) -> AsyncStream<String> {
            let (methods, watcher) = AsyncStream.makeStream(of: String.self)
            lock.withLock { watchers[host] = watcher }
            return methods
        }

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            let host = request.url?.host ?? ""
            let method = request.httpMethod ?? ""
            let watcher = Self.lock.withLock {
                Self.started[host, default: []].append(method)
                return Self.watchers[host]
            }
            watcher?.yield(method)
            guard method != "GET" else { return }
            let body = method == "POST"
                ? #"{"id":"q1","nextUri":"http://\#(host):8080/v1/statement/executing/q1/1"}"#
                : "{}"
            guard let url = request.url,
                  let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: [:])
            else {
                client?.urlProtocol(self, didFailWithError: URLError(.badURL))
                return
            }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(body.utf8))
            client?.urlProtocolDidFinishLoading(self)
        }

        override func stopLoading() {}
    }

    private static func transport() -> URLSessionTrinoTransport {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [Coordinator.self]
        return URLSessionTrinoTransport(tls: TrinoTLSOptions(), configuration: configuration)
    }

    private static func host(_ name: String) -> String {
        "\(name)-\(UUID().uuidString.lowercased()).invalid"
    }

    @Test("A statement sent from a task a Stop already cancelled never reaches the server")
    func cancelledStatementNeverSends() async throws {
        let host = Self.host("stopped")
        let transport = Self.transport()
        let url = try #require(URL(string: "http://\(host):8080/v1/statement"))
        let statement = TrinoHTTPRequest(method: .post, url: url, headers: [:])

        let sent = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await transport.send(statement)
        }

        await #expect(throws: TrinoError.cancelled) { try await sent.value }
        #expect(Coordinator.methods(sentTo: host).isEmpty)
    }

    @Test("Cancelling a running statement's task still sends Trino the DELETE that ends it")
    func stoppedStatementStillSendsItsDelete() async throws {
        let host = Self.host("running")
        let methods = Coordinator.watch(host)
        let client = TrinoStatementClient(
            transport: Self.transport(),
            config: TrinoClientConfig(host: host, user: "analyst"),
            session: TrinoSessionState()
        )

        let run = Task { try await client.execute("SELECT 1") }
        var seen = methods.makeAsyncIterator()
        while let method = await seen.next(), method != "GET" {}
        run.cancel()
        while let method = await seen.next(), method != "DELETE" {}

        await #expect(throws: (any Error).self) { try await run.value }
        #expect(Coordinator.methods(sentTo: host) == ["POST", "GET", "DELETE"])
    }
}
