import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TerminalGlyphRendererTests {
    @Test("Cells are whole pixels at every scale")
    func wholePixelCells() {
        for scale in [1.0, 2.0, 3.0] as [CGFloat] {
            let metrics = TerminalMetrics(font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular), scale: scale)
            #expect((metrics.cellWidth * scale).rounded() == metrics.cellWidth * scale)
            #expect((metrics.cellHeight * scale).rounded() == metrics.cellHeight * scale)
            #expect(metrics.cellWidthPixels > 0 && metrics.cellHeightPixels > 0)
        }
    }

    @Test("Box drawing, blocks and the powerline arrows are drawn by hand, other text by the font")
    func builtinGlyphs() {
        #expect(TerminalBuiltinGlyphs.handles(0x2500))
        #expect(TerminalBuiltinGlyphs.handles(0x259F))
        #expect(TerminalBuiltinGlyphs.handles(0xE0B0))
        #expect(!TerminalBuiltinGlyphs.handles(0x41))
        #expect(terminalBoxGlyphs.count == 128)
        #expect(terminalBoxGlyphs[0x253C] == .lines(up: 1, right: 1, down: 1, left: 1))
    }

    @Test("Each glyph of a live row sits at its column times the cell width")
    func glyphsSitOnTheGrid() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("tp-glyphs-\(UUID().uuidString)")
        let root = folder.appendingPathComponent("credentials")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: folder) }
        let database = folder.appendingPathComponent("tp.sqlite")
        #expect(FileManager.default.createFile(atPath: database.path, contents: Data()))
        let tls = TerminalCliTls(mode: .disable, caFile: nil, clientCert: nil, clientKey: nil, serverName: nil)
        let target = TerminalCliTarget(
            engine: .sqlite, host: "", port: 0, database: database.path, user: "", tls: tls, redisDatabase: nil
        )
        let appearance = try #require(NSAppearance(named: .darkAqua))
        let request = TerminalLaunch.request(
            .cli(target: target, route: .direct, secret: nil, toolPath: "/usr/bin/sqlite3", rootsFile: nil, credentialRoot: root.path, script: nil),
            size: TerminalSize(cols: 80, rows: 24, cellWidthPx: 16, cellHeightPx: 32),
            appearance: appearance
        )
        let wake = TerminalWake()
        let core = try await openTerminal(request: request, listener: wake, cancel: nil)
        defer { core.close() }
        let reader = try #require(TerminalFrameReader(core))
        try await waitUntil(timeout: .seconds(10)) {
            _ = core.drainEvents()
            guard let frame = reader.fetch() else { return false }
            return frame.string(x: 0, y: 0) == "S"
        }
        let frame = try #require(reader.fetch())
        let metrics = TerminalMetrics(font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular), scale: 2)
        let renderer = TerminalGlyphRenderer(metrics: metrics, palette: TerminalPalette.current(for: appearance))
        let shaped = renderer.shape(frame, row: 0, signature: renderer.signature(of: frame, row: 0))

        let positions = shaped.runs.flatMap(\.positions)
        #expect(!positions.isEmpty)
        for point in positions {
            let column = point.x / metrics.cellWidth
            #expect(abs(column - column.rounded()) < 0.001, "x \(point.x) is off the grid")
        }
        #expect(renderer.signature(of: frame, row: 0) == shaped.signature)
        #expect(renderer.signature(of: frame, row: 0) != renderer.signature(of: frame, row: 1))
    }
}
