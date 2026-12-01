import Foundation

// A table's rows, comment and sizes, as sp_spaceused counts them.
public enum MSSQLTableInfoQueries {
    public struct Sizes: Sendable, Equatable {
        public let dataBytes: Int64?
        public let indexBytes: Int64?
        public let totalBytes: Int64?

        public static let unknown = Sizes(dataBytes: nil, indexBytes: nil, totalBytes: nil)

        public init(dataBytes: Int64?, indexBytes: Int64?, totalBytes: Int64?) {
            self.dataBytes = dataBytes
            self.indexBytes = indexBytes
            self.totalBytes = totalBytes
        }
    }

    private static let pageBytes: Int64 = 8_192

    // The rows of the heap or the clustered index. Joined to sys.allocation_units, a partition counts once per unit:
    // twice or three times for a table with LOB or row-overflow data.
    public static func rowsAndComment(schema: String, table: String) -> String {
        """
        SELECT
            (SELECT SUM(p.rows) FROM sys.partitions p
             WHERE p.object_id = t.object_id AND p.index_id IN (0, 1)) AS row_count,
            ep.value AS comment
        FROM sys.tables t
        JOIN sys.schemas s ON t.schema_id = s.schema_id
        LEFT JOIN sys.extended_properties ep
            ON ep.class = 1 AND ep.major_id = t.object_id AND ep.minor_id = 0 AND ep.name = 'MS_Description'
        WHERE t.name = \(MSSQLStringLiteral.quoted(table)) AND s.name = \(MSSQLStringLiteral.quoted(schema))
        """
    }

    // The pages sp_spaceused counts over every index: each reserved one, the data pages of the heap or clustered index
    // with their LOB and row-overflow pages, and each used one. The view needs VIEW DATABASE STATE, which a login that
    // reads the table may lack, so it runs apart from the rows.
    public static func pages(schema: String, table: String) -> String {
        """
        SELECT
            SUM(ps.reserved_page_count) AS reserved_pages,
            SUM(CASE WHEN ps.index_id < 2
                THEN ps.in_row_data_page_count + ps.lob_used_page_count + ps.row_overflow_used_page_count
                ELSE 0 END) AS data_pages,
            SUM(ps.used_page_count) AS used_pages
        FROM sys.dm_db_partition_stats ps
        JOIN sys.tables t ON t.object_id = ps.object_id
        JOIN sys.schemas s ON t.schema_id = s.schema_id
        WHERE t.name = \(MSSQLStringLiteral.quoted(table)) AND s.name = \(MSSQLStringLiteral.quoted(schema))
        """
    }

    // sp_spaceused's arithmetic: the indexes are the used pages that are not data.
    public static func sizes(reservedPages: Int64?, dataPages: Int64?, usedPages: Int64?) -> Sizes {
        func bytes(_ pages: Int64?) -> Int64? {
            guard let pages, pages >= 0 else { return nil }
            let (product, overflow) = pages.multipliedReportingOverflow(by: pageBytes)
            return overflow ? nil : product
        }
        let data = bytes(dataPages)
        let index = bytes(usedPages).flatMap { used in data.map { max(used - $0, 0) } }
        return Sizes(dataBytes: data, indexBytes: index, totalBytes: bytes(reservedPages))
    }
}
