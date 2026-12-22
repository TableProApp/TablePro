import Foundation
import TableProHTTP
import TableProTestSupport
import Testing

@Suite(.timeLimit(.minutes(1)))
struct PluginURLSessionTaskRegistryTests {
    private final class Request: PluginURLSessionCancellable, @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0

        var cancelCount: Int { lock.withLock { count } }

        func cancel() {
            lock.withLock { count += 1 }
        }
    }

    // One stored task handle cancels the request that started last, and nothing once that one has finished.
    @Test("Canceling reaches every request still running, whichever finished in the meantime")
    func cancelsEveryRunningRequest() {
        let registry = PluginURLSessionTaskRegistry()
        let query = Request()
        let ended = Request()
        let read = Request()
        registry.add(query)
        registry.add(ended)
        registry.add(read)
        registry.remove(ended)

        registry.cancelAll()

        #expect(query.cancelCount == 1)
        #expect(read.cancelCount == 1)
        #expect(ended.cancelCount == 0)
    }

    @Test("A box canceled before its task exists cancels the task once it does")
    func cancelsATaskThatComesLater() {
        let registry = PluginURLSessionTaskRegistry()
        let box = PluginURLSessionTaskBox()
        let task = Request()
        registry.add(box)

        registry.cancelAll()
        box.set(task)

        #expect(task.cancelCount == 1)
    }

    @Test("A tracked request is canceled through its registry while it runs")
    func cancelsATrackedRequest() async throws {
        let server = ClickHouseStubServer { _ in nil }
        let session = URLSession(configuration: ClickHouseStubServer.stubConfiguration())
        defer { session.invalidateAndCancel() }
        let registry = PluginURLSessionTaskRegistry()
        let request = URLRequest(url: try #require(URL(string: "http://\(server.host):8123/")))

        let running = Task { try await Self.send(request, through: session, registry: registry) }
        _ = await server.firstRequest { _ in true }
        registry.cancelAll()

        let failure = await #expect(throws: URLError.self) { try await running.value }
        #expect(failure?.code == .cancelled)
    }

    @Test("A tracked request whose task was canceled before it was sent never reaches the server")
    func canceledRequestIsNeverSent() async throws {
        let server = ClickHouseStubServer()
        let session = URLSession(configuration: ClickHouseStubServer.stubConfiguration())
        defer { session.invalidateAndCancel() }
        let registry = PluginURLSessionTaskRegistry()
        let request = URLRequest(url: try #require(URL(string: "http://\(server.host):8123/")))

        let canceled = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await Self.send(request, through: session, registry: registry)
        }
        await #expect(throws: (any Error).self) { try await canceled.value }
        #expect(server.requests.isEmpty)

        _ = try await Self.send(request, through: session, registry: registry)
        #expect(server.requests.count == 1)
    }

    @discardableResult
    private static func send(
        _ request: URLRequest,
        through session: URLSession,
        registry: PluginURLSessionTaskRegistry
    ) async throws -> Data {
        let tracker = PluginTrackedTaskDelegate(registry: registry)
        defer { tracker.finish() }
        return try await session.data(for: request, delegate: tracker, startGate: tracker.startGate).0
    }
}
