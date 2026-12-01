import Foundation
import Testing

@testable import TableProMSSQLCore

struct MSSQLTableInfoQueriesTests {
    @Test("Rows come from the heap or clustered index's partitions alone, never one per allocation unit")
    func rowsReadOncePerPartition() {
        #expect(MSSQLTableInfoQueries.rowsAndComment(schema: "dbo", table: "orders") == """
            SELECT
                (SELECT SUM(p.rows) FROM sys.partitions p
                 WHERE p.object_id = t.object_id AND p.index_id IN (0, 1)) AS row_count,
                ep.value AS comment
            FROM sys.tables t
            JOIN sys.schemas s ON t.schema_id = s.schema_id
            LEFT JOIN sys.extended_properties ep
                ON ep.class = 1 AND ep.major_id = t.object_id AND ep.minor_id = 0 AND ep.name = 'MS_Description'
            WHERE t.name = N'orders' AND s.name = N'dbo'
            """)
    }

    @Test("Pages are counted over every index, as sp_spaceused does")
    func pagesCoverEveryIndex() {
        #expect(MSSQLTableInfoQueries.pages(schema: "dbo", table: "orders") == """
            SELECT
                SUM(ps.reserved_page_count) AS reserved_pages,
                SUM(CASE WHEN ps.index_id < 2
                    THEN ps.in_row_data_page_count + ps.lob_used_page_count + ps.row_overflow_used_page_count
                    ELSE 0 END) AS data_pages,
                SUM(ps.used_page_count) AS used_pages
            FROM sys.dm_db_partition_stats ps
            JOIN sys.tables t ON t.object_id = ps.object_id
            JOIN sys.schemas s ON t.schema_id = s.schema_id
            WHERE t.name = N'orders' AND s.name = N'dbo'
            """)
    }

    @Test("A name with a quote stays one literal")
    func quotedNames() {
        let sql = MSSQLTableInfoQueries.pages(schema: "o'brien", table: "it's")
        #expect(sql.contains("t.name = N'it''s' AND s.name = N'o''brien'"))
    }

    @Test("The indexes are the used pages that are not data, and the total is every reserved page")
    func sizesFollowSpSpaceused() {
        let sizes = MSSQLTableInfoQueries.sizes(reservedPages: 200, dataPages: 120, usedPages: 180)
        #expect(sizes == MSSQLTableInfoQueries.Sizes(dataBytes: 983_040, indexBytes: 491_520, totalBytes: 1_638_400))
    }

    @Test("An object with no partitions sums to nothing, and nothing is invented for it")
    func missingPages() {
        #expect(MSSQLTableInfoQueries.sizes(reservedPages: nil, dataPages: nil, usedPages: nil) == .unknown)
        let partial = MSSQLTableInfoQueries.sizes(reservedPages: 10, dataPages: nil, usedPages: 8)
        #expect(partial == MSSQLTableInfoQueries.Sizes(dataBytes: nil, indexBytes: nil, totalBytes: 81_920))
    }
}
