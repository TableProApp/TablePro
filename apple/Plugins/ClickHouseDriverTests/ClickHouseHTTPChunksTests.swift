import Foundation
import TableProHTTP
import TableProPluginKit
import TableProTestSupport
import Testing

@Suite(.timeLimit(.minutes(2)))
struct ClickHouseHTTPChunksTests {
    private static func chunks(
        from server: LargeAnswerServer,
        reportedWait: Duration = .seconds(5)
    ) throws -> ClickHouseHTTPChunks {
        let request = URLRequest(url: try #require(URL(string: "http://127.0.0.1:\(server.port)/")))
        let held = HeldBackSession(like: URLSession(configuration: .ephemeral), reportedWait: reportedWait)
        return ClickHouseHTTPChunks(session: held.urlSession, request: request, held: held)
    }

    @Test("An export whose reader stalls still reads the whole answer")
    func readsTheWholeAnswerAfterAStall() async throws {
        let server = try LargeAnswerServer(chunkCount: 200)
        try await server.start()
        defer { server.stop() }

        var total = 0
        try await Self.chunks(from: server).forEachChunk { chunk in
            if total == 0 { try await Task.sleep(for: .seconds(1)) }
            total += chunk.count
        }
        #expect(total == server.byteCount)
    }

    @Test("An export the server dropped for its slow destination says so, not that the network failed")
    func namesTheSlowDestination() async throws {
        let server = try LargeAnswerServer(chunkCount: 400, givesUpAfter: .milliseconds(500))
        try await server.start()
        defer { server.stop() }
        let chunks = try Self.chunks(from: server, reportedWait: .seconds(1))

        var isFirst = true
        do {
            try await chunks.forEachChunk { _ in
                if isFirst { try await Task.sleep(for: .seconds(3)) }
                isFirst = false
            }
            Issue.record("The answer arrived whole")
        } catch HeldBackReadError.serverClosed(let seconds) {
            #expect(seconds >= 2)
        }
    }

    // A gigabyte of rows a kilobyte wide, from a server that ignores the row limit. What follows is the KILL QUERY.
    private static func endlessTable() throws -> LargeAnswerServer {
        let row = String(repeating: "x", count: 1_023) + "\n"
        return try LargeAnswerServer(
            chunkCount: 4_000, answersOnlyTheFirstRequest: true, start: "v\nString\n", chunk: String(repeating: row, count: 256)
        )
    }

    private static func driver(for server: LargeAnswerServer) -> ClickHousePluginDriver {
        let driver = ClickHousePluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "default", password: "", database: "default"
        ))
        driver.session = URLSession(configuration: .ephemeral)
        return driver
    }

    @Test("A grid read that has its rows ends the download at once")
    func rowLimitEndsTheDownload() async throws {
        let server = try Self.endlessTable()
        try await server.start()
        defer { server.stop() }

        let result = try await Self.driver(for: server).executeBoundedQuery(query: "SELECT v FROM t", rowCap: 10)
        #expect(result?.rows.count == 10)
        #expect(result?.isTruncated == true)
        try await waitUntil { server.droppedConnectionCount == 1 }
        #expect(server.writtenByteCount < server.byteCount / 4)
    }

    @Test("Stop ends the download of a grid read at once")
    func stopEndsTheDownload() async throws {
        let server = try Self.endlessTable()
        try await server.start()
        defer { server.stop() }
        let driver = Self.driver(for: server)

        let read = Task { try await driver.executeBoundedQuery(query: "SELECT v FROM t", rowCap: 5_000_000) }
        try await waitUntil { server.writtenByteCount > 0 }
        read.cancel()
        // The rows so far, or an error: a read without a byte limit may end either way.
        _ = await read.result
        try await waitUntil { server.droppedConnectionCount == 1 }
        #expect(server.writtenByteCount < server.byteCount / 2)
    }

    @Test("Disconnecting ends an export, which reads on a session of its own")
    func disconnectEndsAnExport() async throws {
        let server = ClickHouseStubServer { _ in nil }
        let driver = server.connectedDriver()
        let export = Task {
            for try await _ in driver.streamRows(query: "SELECT 'export'") {}
        }
        let sent = await server.firstRequest { $0.body == "SELECT 'export'" }
        #expect(sent != nil)

        driver.disconnect()
        await #expect(throws: (any Error).self) { try await export.value }
    }
}
