//
//  TableMetadataFormatTests.swift
//  TableProTests
//
//  The sizes the Table Info pane shows.
//

import Foundation
@testable import TablePro
import Testing

struct TableMetadataFormatTests {
    private static func metadata(data: Int64?, index: Int64?, total: Int64?) -> TableMetadata {
        TableMetadata(
            tableName: "track",
            dataSize: data,
            indexSize: index,
            totalSize: total,
            avgRowLength: nil,
            rowCount: nil,
            comment: nil,
            engine: nil,
            collation: nil,
            createTime: nil,
            updateTime: nil
        )
    }

    @Test("A size the engine doesn't report has no row, so SQLite shows no Size section")
    func unreportedSizesAreLeftOut() {
        #expect(Self.metadata(data: nil, index: nil, total: nil).reportedSizes.isEmpty)

        let totalOnly = Self.metadata(data: nil, index: nil, total: 512).reportedSizes
        #expect(totalOnly.map(\.label) == [String(localized: "Total")])
        #expect(totalOnly.map(\.value) == ["512 B"])
    }

    @Test("Reported sizes keep their order, an empty index included")
    func reportedSizes() {
        let sizes = Self.metadata(data: 1_024, index: 0, total: 1_024).reportedSizes
        #expect(sizes.map(\.label) == [String(localized: "Data"), String(localized: "Indexes"), String(localized: "Total")])
        #expect(sizes.map(\.value) == ["1.0 KB", "0 B", "1.0 KB"])
    }

    @Test("Zero is reported as zero rather than as unknown")
    func zeroIsNotUnknown() {
        #expect(TableMetadata.formatSize(0) == "0 B")
    }

    @Test("Bytes stay bytes and larger sizes take a unit")
    func sizesCarryTheirUnit() {
        #expect(TableMetadata.formatSize(512) == "512 B")
        #expect(TableMetadata.formatSize(1_024).hasSuffix("KB"))
        #expect(TableMetadata.formatSize(1_048_576).hasSuffix("MB"))
    }
}
