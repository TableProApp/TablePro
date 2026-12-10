import Foundation
import TableProTabularIO

public enum TabularRaggedRows {
    // Keys of the rows still in the table whose field count differs from the first row's. A source row's key is its
    // row number, so an inserted row, which has no source line, is never one.
    public static func keys(
        in table: TabularTable,
        progress: @escaping @Sendable (Double) -> Void = { _ in }
    ) async throws -> [Int] {
        guard let source = table.source as? DelimitedSource else { return [] }
        let chunks = try await TabularScanEngine.forEachChunk(of: 0..<source.rowCount, progress: progress) { chunk, counter in
            let rows = source.raggedRows(in: chunk)
            counter.add(chunk.count)
            return rows
        }
        let present = Set(table.rowOrder.keys)
        return chunks.flatMap { $0 }.filter { $0 != table.headerRowKey && present.contains($0) }
    }
}
