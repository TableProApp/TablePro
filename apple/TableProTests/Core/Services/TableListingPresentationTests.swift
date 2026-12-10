// Show All Tables in people's words, whatever names the driver's listing gives its columns.

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct TableListingPresentationTests {
    private func listing() -> TableRows {
        TableRows.from(
            queryRows: [
                [.text("public"), .text("orders"), .text("TABLE"), .text("1200"), .text("8192"), .text("16384"), .text("4096"), .text("Orders")],
                [.text("public"), .text("monthly_revenue"), .text("MATERIALIZED VIEW"), .text("12"), .text("2048000"), .text("0"), .text("0"), .null]
            ],
            columns: ["schema", "name", "kind", "estimated_rows", "total_size", "data_size", "index_size", "comment"],
            columnTypes: Array(repeating: .text(rawType: nil), count: 8)
        )
    }

    @Test("The shared columns come first, titled, and the schema the tab names is dropped")
    func columnsInOrder() {
        let result = TableListingPresentation.present(listing())
        #expect(result.rows.columns == [
            String(localized: "Name"), String(localized: "Kind"), String(localized: "Rows"), String(localized: "Size"),
            String(localized: "Indexes"), String(localized: "Comment"), String(localized: "Data")
        ])
    }

    @Test("Sizes read as the Finder writes them, rows grouped, and the kind as a word")
    func formatsValues() {
        let result = TableListingPresentation.present(listing())
        let first = result.rows.rows[0]
        #expect(first[1].asText == String(localized: "Table"))
        #expect(first[2].asText == Int64(1200).formatted(.number))
        #expect(first[3].asText == ByteCountFormatter.string(fromByteCount: 8192, countStyle: .file))
        #expect(TableListingPresentation.byteText(0).hasPrefix("0"))
        #expect(result.rows.rows[1][1].asText == String(localized: "Materialized View"))
    }

    @Test("A size a driver already wrote out is kept as it came")
    func keepsPreformattedText() {
        #expect(TableListingPresentation.format(.text("16 kB"), as: .bytes).asText == "16 kB")
        #expect(TableListingPresentation.kindTitle("BASE TABLE") == String(localized: "Table"))
        #expect(TableListingPresentation.kindTitle("EXTERNAL TABLE") == "External Table")
    }

    @Test("Size sorts by the number of bytes, not by its text")
    func sortsBySize() {
        let result = TableListingPresentation.present(listing())
        let sizeColumn = 3
        let sorted = TableListingPresentation.sorted(
            result,
            by: SortState(columns: [SortColumn(columnIndex: sizeColumn, direction: .descending, columnName: "Size")], source: .user)
        )
        #expect(sorted.rows.map { $0[0].asText } == ["monthly_revenue", "orders"])
    }
}
