import Foundation
import TableProHTTP
import TableProTestSupport
import Testing

@Suite(.timeLimit(.minutes(2)))
struct HeldBackBodyTests {
    private struct Enough: Error {}
    private final class Lender: NSObject, URLSessionDelegate {}

    private static func request(_ server: LargeAnswerServer) throws -> URLRequest {
        URLRequest(url: try #require(URL(string: "http://127.0.0.1:\(server.port)/")))
    }

    @Test("A stalled reader gets the whole answer, and the download waits for it")
    func readsTheWholeAnswer() async throws {
        let server = try LargeAnswerServer(chunkCount: 800)
        try await server.start()
        defer { server.stop() }

        var total = 0
        var writtenDuringTheStall = 0
        let response = try await HeldBackBody(Self.request(server), like: URLSession(configuration: .ephemeral)).read { _, chunk in
            if total == 0 {
                try await Task.sleep(for: .seconds(1))
                writtenDuringTheStall = server.writtenByteCount
            }
            total += chunk.count
        }
        #expect(response.statusCode == 200)
        #expect(total == server.byteCount)
        #expect(writtenDuringTheStall < server.byteCount / 4)
    }

    @Test("A refused request keeps its status and its text")
    func keepsTheStatus() async throws {
        let server = try LargeAnswerServer(chunkCount: 0, status: 403, start: "no")
        try await server.start()
        defer { server.stop() }
        var text = Data()
        let response = try await HeldBackBody(Self.request(server), like: URLSession(configuration: .ephemeral)).read { _, chunk in
            text += chunk
        }
        #expect(response.statusCode == 403)
        #expect(String(bytes: text, encoding: .utf8) == "no")
    }

    enum Ending: CaseIterable { case whole, stoppedByTheReader, cancelled, droppedByTheServer, neverRead }

    @Test("However a read ends, its session and the delegate it borrowed are let go", arguments: Ending.allCases)
    func letsGoOfItsSession(_ ending: Ending) async throws {
        let server = try LargeAnswerServer(
            chunkCount: ending == .whole ? 4 : 400, givesUpAfter: ending == .droppedByTheServer ? .milliseconds(300) : nil
        )
        try await server.start()
        defer { server.stop() }
        weak var delegate: Lender?
        do {
            let lender = Lender()
            delegate = lender
            let session = URLSession(configuration: .ephemeral, delegate: lender, delegateQueue: nil)
            let body = HeldBackBody(try Self.request(server), like: session)
            session.invalidateAndCancel()
            let read = Task {
                guard ending != .neverRead else { return }
                var isFirst = true
                _ = try await body.read { _, _ in
                    defer { isFirst = false }
                    switch ending {
                    case .stoppedByTheReader: throw Enough()
                    case .cancelled where isFirst: try await Task.sleep(for: .seconds(60))
                    case .droppedByTheServer where isFirst: try await Task.sleep(for: .seconds(2))
                    default: break
                    }
                }
            }
            if ending == .cancelled {
                try await waitUntil { server.writtenByteCount > 0 }
                read.cancel()
            }
            switch ending {
            case .whole, .neverRead: try await read.value
            default: await #expect(throws: (any Error).self) { try await read.value }
            }
        }
        try await waitUntil { delegate == nil }
    }

    @Test("Lines come out whole however the chunks cut them, and only a line feed ends one")
    func splitsLines() {
        let text = "{\"a\":1}\r\n\n{\"b\":\"x\u{2028}y\"}\nlast"
        let bytes = Data(text.utf8)
        for size in 1...bytes.count {
            var lines = ByteLines()
            var found: [Data] = []
            for start in stride(from: 0, to: bytes.count, by: size) {
                found += lines.take(bytes[start..<min(start + size, bytes.count)])
            }
            if let rest = lines.rest() { found.append(rest) }
            #expect(found.map { String(bytes: $0, encoding: .utf8) } == ["{\"a\":1}", "", "{\"b\":\"x\u{2028}y\"}", "last"])
        }
    }
}
