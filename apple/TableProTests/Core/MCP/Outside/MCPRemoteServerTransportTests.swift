import Foundation
@testable import TablePro
import TableProMCP
import TableProTestSupport
import Testing

struct MCPRemoteServerTransportTests {
    // Issues a session to a request without one and never answers a request with one. A server named silent answers
    // nothing, and one named slow answers the end of its session a byte at a time and never finishes.
    private final class Server: URLProtocol, @unchecked Sendable {
        private let lock = NSLock()
        private var isStopped = false

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            let ends = request.httpMethod == "DELETE"
            guard ends || request.value(forHTTPHeaderField: "Mcp-Session-Id") == nil,
                  let url = request.url, url.host != "silent.invalid",
                  let response = HTTPURLResponse(
                      url: url, statusCode: 200, httpVersion: nil,
                      headerFields: ["Content-Type": "application/json", "Mcp-Session-Id": "s"]
                  )
            else { return }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            if ends, url.host == "slow.invalid" { return sendNext() }
            client?.urlProtocol(self, didLoad: Data(#"{"jsonrpc":"2.0","id":1,"result":{}}"#.utf8))
            client?.urlProtocolDidFinishLoading(self)
        }

        override func stopLoading() {
            lock.withLock { isStopped = true }
        }

        private func sendNext() {
            DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(20)) { [self] in
                guard !lock.withLock({ isStopped }) else { return }
                client?.urlProtocol(self, didLoad: Data(" ".utf8))
                sendNext()
            }
        }
    }

    // The requests in the order the system made them. `onRequest` runs while it makes one.
    private final class Requests: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        private let lock = NSLock()
        private var made: [String] = []
        private var action: (@Sendable () -> Void)?

        var methods: [String] { lock.withLock { made } }

        func onRequest(_ action: @escaping @Sendable () -> Void) {
            lock.withLock { self.action = action }
        }

        func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
            let action = lock.withLock {
                made.append(task.originalRequest?.httpMethod ?? "")
                defer { self.action = nil }
                return self.action
            }
            action?()
        }
    }

    private static func transport(
        host: String = "mcp.invalid", timeout: Duration = .seconds(30), _ requests: Requests
    ) throws -> MCPRemoteServerTransport {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [Server.self]
        return MCPRemoteServerTransport(
            endpoint: try #require(URL(string: "https://\(host)/mcp")),
            bearerToken: "token",
            timeout: timeout,
            urlSession: URLSession(configuration: configuration, delegate: requests, delegateQueue: nil)
        )
    }

    private static let body = Data("{}".utf8)

    @Test("Closing a server while a call to it is being made ends the call")
    func closeDuringACall() async throws {
        let requests = Requests()
        let transport = try Self.transport(host: "silent.invalid", requests)
        requests.onRequest {
            Task { await transport.close() }
            // Long enough for the close to reach the session before the request is out of its maker's hands.
            Thread.sleep(forTimeInterval: 0.1)
        }

        let error = await BoundedCall.result { () -> MCPClientError? in
            do {
                _ = try await transport.send(request: Self.body)
                return nil
            } catch {
                return error as? MCPClientError
            }
        }
        guard case .transport = try #require(error) else {
            Issue.record("The call ended with \(String(describing: error))")
            return
        }
        #expect(requests.methods == ["POST"])
    }

    @Test("No call to a server starts once its session is being ended")
    func noCallAfterTheSessionEnds() async throws {
        for _ in 0 ..< 200 {
            let requests = Requests()
            let transport = try Self.transport(requests)
            _ = try await transport.send(request: Self.body, isInitialize: true)

            let call = Task { try await transport.send(request: Self.body) }
            await Task.yield()
            let ended: Bool? = await BoundedCall.result {
                await transport.close()
                _ = await call.result
                return true
            }
            #expect(ended == true)
            #expect(requests.methods.last == "DELETE")
        }
    }

    @Test("A server that never finishes ending its session is given up on")
    func slowEndOfSession() async throws {
        let requests = Requests()
        let transport = try Self.transport(host: "slow.invalid", timeout: .seconds(1), requests)
        _ = try await transport.send(request: Self.body, isInitialize: true)

        let ended: Bool? = await BoundedCall.result {
            await transport.close()
            return true
        }
        #expect(ended == true)
        #expect(requests.methods == ["POST", "DELETE"])
    }
}
