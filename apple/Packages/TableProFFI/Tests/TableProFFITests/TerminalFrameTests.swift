import Foundation
import TableProFFI
import TableProFFIC
import Testing

// terminal_abi.h as Swift reads it. build-core.sh builds the macOS slice with the terminal, so a live sqlite3 runs here.
struct TerminalFrameTests {
    @Test func theHeaderKeepsTheLayoutOfTheRustStructs() {
        #expect(MemoryLayout<TpTermFrame>.size == 128)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.foreground) == 32)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.text_len) == 84)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.row_data) == 88)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.text) == 104)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.links) == 112)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.link_count) == 120)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.link_id_count) == 124)
        #expect(MemoryLayout<TpTermRow>.size == 32)
        #expect(MemoryLayout<TpTermRow>.offset(of: \.y) == 16)
        #expect(MemoryLayout<TpTermCell>.size == 20)
        #expect(MemoryLayout<TpTermCell>.offset(of: \.flags) == 16)
        #expect(MemoryLayout<TpTermCell>.offset(of: \.width) == 18)
        #expect(MemoryLayout<TpTermCellRect>.size == 16)
        #expect(MemoryLayout<TpTermCellRect>.offset(of: \.height) == 12)
    }

    @Test func aNullViewAnswersNullFalseAndZero() {
        var length: UInt64 = 7
        var units: UInt64 = 7
        var rect = TpTermCellRect()

        #expect(tablepro_terminal_view_fetch(nil) == nil)
        #expect(tablepro_terminal_view_announcement(nil, &length) == nil)
        #expect(length == 0)
        #expect(tablepro_terminal_view_text(nil, &length, &units) == nil)
        #expect(units == 0)
        #expect(tablepro_terminal_view_line_count(nil) == 0)
        #expect(!tablepro_terminal_view_offset_cell(nil, 0, &rect))
        #expect(tablepro_terminal_view_link_uri(nil, 1, &length) == nil)
        tablepro_terminal_view_free(nil)
        #expect(TerminalFrameReader(address: 0) == nil)
    }

    @Test func safeModeGatesAClientAsOneWrite() throws {
        #expect(try terminalCliGate(level: .readOnly) == .refuse)
        #expect(try terminalCliGate(level: .silent) == .run)
    }

    @Test func aLiveSqliteFrameReachesTheReaderAndItsTextModelAndAClearEmptiesTheHistory() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-terminal-\(UUID().uuidString)")
        let root = folder.appendingPathComponent("credentials")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: folder) }
        let database = folder.appendingPathComponent("tp.sqlite")
        #expect(FileManager.default.createFile(atPath: database.path, contents: Data()))

        let wakes = Wakes()
        let session = try await openTerminal(
            request: sqliteRequest(database: database.path, root: root.path), listener: wakes, cancel: nil
        )
        defer { session.close() }
        let reader = try #require(TerminalFrameReader(session))
        let deadline = Task {
            try? await Task.sleep(for: .seconds(10))
            wakes.stop()
        }
        defer { deadline.cancel() }
        var woken = wakes.stream.makeAsyncIterator()

        let frame = try await fetched(of: reader, session: session, wakes: &woken) {
            $0.contains("SQLite version") && ($0.contains("sqlite>") || $0.contains("sqlite->"))
        }
        let model = reader.textModel
        #expect(model.string.contains("SQLite version"))
        #expect(model.utf16Count == model.string.utf16.count)
        #expect(model.lineCount >= 2)
        #expect(rows(of: frame).joined(separator: "\n").contains("SQLite version"))
        let banner = try #require(model.lineRange(0))
        #expect(model.substring(banner)?.hasPrefix("SQLite version") == true)
        #expect(model.offset(ofCellX: 0, y: 0) == 0)
        #expect(model.cellRect(at: 0) == TerminalCellRect(x: 0, y: 0, width: 1, height: 1))
        #expect(model.caret != nil)
        #expect(frame.linkID(x: 0, y: 0) == 0)

        // The system sqlite3's prompt names its version and the file, so the cursor's row is read off the screen.
        let prompt = try #require(rows(of: frame).last { !$0.isEmpty })
        session.clear()
        let cleared = try await fetched(of: reader, session: session, wakes: &woken) { !$0.contains("SQLite version") }
        #expect(!(try await session.text(range: .scrollback)).contains("SQLite version"))
        #expect(rows(of: cleared).first == prompt)
    }

    private func sqliteRequest(database: String, root: String) -> TerminalRequest {
        let tls = TerminalCliTls(mode: .disable, caFile: nil, clientCert: nil, clientKey: nil, serverName: nil)
        let target = TerminalCliTarget(
            engine: .sqlite, host: "", port: 0, database: database, user: "", tls: tls, redisDatabase: nil
        )
        let gray = { (level: UInt8) in TerminalColor(red: level, green: level, blue: level) }
        return TerminalRequest(
            command: .cli(
                target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil,
                credentialRoot: root, script: nil
            ),
            size: TerminalSize(cols: 80, rows: 24, cellWidthPx: 8, cellHeightPx: 16),
            scrollbackLines: 1_000,
            theme: TerminalTheme(foreground: gray(255), background: gray(0), cursor: nil, palette: []),
            optionAsAlt: .off,
            cwd: nil,
            env: [],
            envRemove: [],
            appVersion: ""
        )
    }

    // Drains and fetches after each wake until the frame's rows pass `shown`, as the app does.
    private func fetched(
        of reader: TerminalFrameReader,
        session: TerminalSession,
        wakes: inout AsyncStream<Void>.Iterator,
        until shown: (String) -> Bool
    ) async throws -> TerminalFrame {
        var last = ""
        while true {
            _ = session.drainEvents()
            if let frame = reader.fetch() {
                last = rows(of: frame).joined(separator: "\n")
                if shown(last) {
                    return frame
                }
            }
            guard await wakes.next() != nil else {
                Issue.record("the terminal never showed what the test waited for: \(last)")
                throw CancellationError()
            }
        }
    }

    private func rows(of frame: TerminalFrame) -> [String] {
        (0..<frame.rows).map { y in
            (0..<frame.cols).map { x -> String in
                let cell = frame.cell(x: x, y: y)
                let text = frame.string(x: x, y: y)
                return text.isEmpty && cell.width != 0 ? " " : text
            }
            .joined()
            .replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression)
        }
    }
}

// Keeps the newest wake only: each one means drain and fetch again.
private final class Wakes: TerminalListener {
    let stream: AsyncStream<Void>
    private let continuation: AsyncStream<Void>.Continuation

    init() {
        (stream, continuation) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    func eventsPending() {
        continuation.yield()
    }

    func stop() {
        continuation.finish()
    }
}
