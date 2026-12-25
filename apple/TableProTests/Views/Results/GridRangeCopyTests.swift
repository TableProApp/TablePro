import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

extension GlobalStateSuites {
    @Suite(.recordingClipboard)
    @MainActor
    struct GridRangeCopyTests {
        private func grid(rowCount: Int) -> CommandGrid {
            CommandGrid(TableRows.from(
                queryRows: (0..<rowCount).map { [.text("\($0)"), .text("v\($0)")] },
                columns: ["id", "value"],
                columnTypes: [.integer(rawType: "INT"), .text(rawType: "TEXT")]
            ))
        }

        private static func block(rowCount: Int) -> GridSelection {
            .single(
                GridRect(rows: 0...(rowCount - 1), columns: 0...1),
                anchor: GridCoord(row: 0, displayColumn: 0),
                active: GridCoord(row: rowCount - 1, displayColumn: 1)
            )
        }

        @Test("a long cell copy holds every row and nothing but the rows")
        func longCopyHoldsEveryRow() async throws {
            let clipboard = try #require(RecordingClipboard.current)
            let rowCount = 50_002

            let commandGrid = grid(rowCount: rowCount)
            commandGrid.commands.copyRange(Self.block(rowCount: rowCount))
            await GridRowsCopy.drainForTesting()

            let lines = clipboard.text?.components(separatedBy: "\n") ?? []
            #expect(lines.count == rowCount)
            #expect(lines.first == "0\tv0")
            #expect(lines.last == "\(rowCount - 1)\tv\(rowCount - 1)")
            #expect(clipboard.gridCells?.fields.count == rowCount)
        }

        @Test("a short cell copy is on the clipboard at once")
        func shortCopyIsWrittenAtOnce() throws {
            let clipboard = try #require(RecordingClipboard.current)

            let commandGrid = grid(rowCount: 3)
            commandGrid.commands.copyRange(Self.block(rowCount: 3))

            #expect(clipboard.text == "0\tv0\n1\tv1\n2\tv2")
        }
    }
}
