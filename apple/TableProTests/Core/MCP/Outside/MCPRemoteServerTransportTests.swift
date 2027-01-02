import Foundation
@testable import TablePro
import TableProMCP
import TableProTestSupport
import Testing

struct MCPRemoteServerTransportTests {
    // Ends the chat session's hold on the server while the system makes the request.
    private final class ClosesAtOnce: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        private let lock = NSLock()
        private var transport: MCPRemoteServerTransport?

        func close(_ transport: MCPRemoteServerTransport) {
            lock.withLock { self.transport = transport }
        }

        func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
            guard let transport = lock.withLock({ transport }) else { return }
            Task { await transport.close() }
            // Long enough for the close to reach the session before the request is out of its maker's hands.
            Thread.sleep(forTimeInterval: 0.1)
        }
    }

    @Test("Closing a server while a call to it is being made ends the call")
    func closeDuringACall() async throws {
        let server = try LoopbackHTTPResponder { _ in LoopbackResponse(status: 200, body: "{}") }
        try await server.start()
        defer { server.stop() }
        let delegate = ClosesAtOnce()
        let transport = MCPRemoteServerTransport(
            endpoint: server.url("/mcp"),
            bearerToken: "token",
            timeout: .seconds(30),
            urlSession: URLSession(configuration: .ephemeral, delegate: delegate, delegateQueue: nil)
        )
        delegate.close(transport)

        let failed = await BoundedCall.result {
            do {
                _ = try await transport.send(request: Data("{}".utf8))
                return false
            } catch {
                return true
            }
        }
        #expect(failed == true)
        await #expect(throws: MCPClientError.self) { _ = try await transport.send(request: Data("{}".utf8)) }
    }
}
