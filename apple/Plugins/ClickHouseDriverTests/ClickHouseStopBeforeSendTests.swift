import Foundation
import TableProPluginKit
import Testing

// Stop cancels the task awaiting a statement, and the KILL QUERY that cancel sends names a query the server has not
// seen yet. A request that has not started has to stay unsent.
@Suite(.timeLimit(.minutes(1)))
struct ClickHouseStopBeforeSendTests {
    private static func failure(ofCancelled body: @escaping @Sendable () async throws -> Void) async -> (any Error)? {
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            try await body()
        }
        do {
            try await task.value
            return nil
        } catch {
            return error
        }
    }

    @Test("A statement whose task was cancelled before it was sent never reaches the server")
    func cancelledStatementIsNeverSent() async throws {
        let server = ClickHouseStubServer()
        let driver = server.connectedDriver()

        let failure = await Self.failure {
            _ = try await driver.executeUserQuery(
                query: "INSERT INTO t VALUES (1)", rowCap: nil, parameters: nil, context: PluginStatementContext()
            )
        }
        _ = try await driver.execute(query: "SELECT 'after'")

        #expect(failure is CancellationError)
        #expect(server.requests.contains { $0.body == "SELECT 'after'" })
        #expect(!server.requests.contains { $0.body == "INSERT INTO t VALUES (1)" })
    }

    @Test("A capped read whose task was cancelled before it was sent never reaches the server")
    func cancelledBoundedReadIsNeverSent() async throws {
        let server = ClickHouseStubServer()
        let driver = server.connectedDriver()

        let failure = await Self.failure {
            _ = try await driver.executeBoundedQuery(query: "SELECT 'capped'", rowCap: 10)
        }
        _ = try await driver.execute(query: "SELECT 'after'")

        #expect(failure is CancellationError)
        #expect(server.requests.contains { $0.body == "SELECT 'after'" })
        #expect(!server.requests.contains { $0.body.hasPrefix("SELECT 'capped'") })
    }

    @Test("A streamed read whose task was cancelled before its transfer started never sends its request")
    func cancelledStreamTransferIsNeverSent() async throws {
        let server = ClickHouseStubServer()
        let driver = server.connectedDriver()
        let session = try #require(driver.session)
        let request = URLRequest(url: try #require(URL(string: "http://\(server.host):8123/?query_id=streamed")))

        let failure = await Self.failure {
            let chunks = ClickHouseHTTPChunks(session: session, request: request)
            try await chunks.forEachChunk { _ in }
        }
        _ = try await driver.execute(query: "SELECT 'after'")

        #expect(failure is CancellationError)
        #expect(server.requests.contains { $0.body == "SELECT 'after'" })
        #expect(!server.requests.contains { $0.item("query_id") == "streamed" })
    }

    @Test("A request cancelled through its box before the request was made is never sent")
    func requestCancelledThroughItsBoxIsNeverSent() async throws {
        let server = ClickHouseStubServer()
        let driver = server.connectedDriver()
        let session = try #require(driver.session)
        let request = URLRequest(url: try #require(URL(string: "http://\(server.host):8123/?query_id=boxed")))
        let box = PluginURLSessionTaskBox()
        box.cancel()

        let chunks = ClickHouseHTTPChunks(session: session, request: request, requestBox: box)
        await #expect(throws: (any Error).self) { try await chunks.forEachChunk { _ in } }
        _ = try await driver.execute(query: "SELECT 'after'")

        #expect(server.requests.contains { $0.body == "SELECT 'after'" })
        #expect(!server.requests.contains { $0.item("query_id") == "boxed" })
    }
}
