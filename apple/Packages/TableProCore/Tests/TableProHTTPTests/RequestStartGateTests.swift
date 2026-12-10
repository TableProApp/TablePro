import Foundation
import TableProHTTP
import Testing

struct RequestStartGateTests {
    // Counts the requests that started loading, per host, so the cases never read each other's.
    private final class StartCounter: URLProtocol, @unchecked Sendable {
        private static let lock = NSLock()
        nonisolated(unsafe) private static var started: [String: Int] = [:]

        static func starts(of host: String) -> Int {
            lock.withLock { started[host, default: 0] }
        }

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            let host = request.url?.host ?? ""
            Self.lock.withLock { Self.started[host, default: 0] += 1 }
            guard let url = request.url,
                  let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: [:])
            else {
                client?.urlProtocol(self, didFailWithError: URLError(.badURL))
                return
            }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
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

    private static func session() -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [StartCounter.self]
        return URLSession(configuration: configuration)
    }

    private static func request(_ host: String) throws -> URLRequest {
        URLRequest(url: try #require(URL(string: "https://\(host)/statement")))
    }

    @Test("A request whose task was cancelled before it was made never starts")
    func cancelledTaskSendsNothing() async throws {
        let host = "cancelled-\(UUID().uuidString.lowercased()).invalid"
        let session = Self.session()
        let request = try Self.request(host)

        let sent = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            let delegate = Adopting()
            return try await session.data(for: request, delegate: delegate, startGate: delegate.gate)
        }

        let failure = await #expect(throws: URLError.self) { try await sent.value }
        #expect(failure?.code == .cancelled)
        #expect(StartCounter.starts(of: host) == 0)
    }

    @Test("A request from a live task starts and answers")
    func liveTaskSends() async throws {
        let host = "live-\(UUID().uuidString.lowercased()).invalid"
        let delegate = Adopting()

        let (_, response) = try await Self.session().data(
            for: try Self.request(host), delegate: delegate, startGate: delegate.gate
        )

        #expect((response as? HTTPURLResponse)?.statusCode == 200)
        #expect(StartCounter.starts(of: host) == 1)
    }
}
