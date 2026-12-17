import Foundation

// An unknown release gets the 11g forms: ROWNUM runs on every release, the row limiting clause only from 12.1.
// The helper aliases are quoted lowercase, so only a quoted lowercase column can collide with one, and stay under
// the 30 bytes 11.2 allows (ORA-00972).
public enum OracleRowLimit {
    public static func leadingRows(of statement: String, limit: Int, release: OracleServerRelease?) -> String {
        let statement = closed(statement)
        if release?.hasRowLimitingClause == true {
            return "\(statement) FETCH FIRST \(limit) ROWS ONLY"
        }
        return "SELECT * FROM (\(statement)) WHERE ROWNUM <= \(limit)"
    }

    // `columns` are the ones `statement` returns. Nil on 11g for a later page with no columns: the row number has to
    // be projected away, and `*` would show it.
    public static func page(
        of statement: String,
        columns: [String],
        limit: Int,
        offset: Int,
        release: OracleServerRelease?
    ) -> String? {
        guard offset > 0 else { return leadingRows(of: statement, limit: limit, release: release) }
        let statement = closed(statement)
        if release?.hasRowLimitingClause == true {
            return "\(statement) OFFSET \(offset) ROWS FETCH NEXT \(limit) ROWS ONLY"
        }
        guard !columns.isEmpty else { return nil }

        let rowNumber = quote(rowNumberAlias(avoiding: columns))
        let projection = columns.map(quote).joined(separator: ", ")
        let end = pageEnd(limit: limit, offset: offset)
        let numbered = "SELECT \"tablepro_page\".*, ROWNUM \(rowNumber) FROM (\(statement)) \"tablepro_page\" WHERE ROWNUM <= \(end)"
        // Without the outer ORDER BY nothing promises the page keeps the inner order.
        return "SELECT \(projection) FROM (\(numbered)) WHERE \(rowNumber) > \(offset) ORDER BY \(rowNumber)"
    }

    public static func tablePage(
        from source: String,
        where condition: String?,
        orderBy: String?,
        columns: [String],
        limit: Int,
        offset: Int,
        release: OracleServerRelease?
    ) -> String {
        let filter = condition.flatMap { $0.isEmpty ? nil : " WHERE \(closed($0))" } ?? ""
        let sort = orderBy.flatMap { $0.isEmpty ? nil : " \($0)" } ?? ""
        // `*` wherever it can, so a first page shows the table as it is now: a list the host read earlier can name a
        // column another session dropped. A later 11g page names the columns, to leave out its row number, each once
        // inside, since an inline view refuses a repeated name (ORA-00918).
        let namesColumns = offset > 0 && release?.hasRowLimitingClause != true && !columns.isEmpty
        let projection = namesColumns ? namedOnce(columns).map(quote).joined(separator: ", ") : "*"
        let statement = "SELECT \(projection) FROM \(source)\(filter)\(sort)"
        if let page = page(of: statement, columns: columns, limit: limit, offset: offset, release: release) {
            return page
        }

        // A tab restored on a later page whose schema read failed has no columns. A page of the source's own ROWIDs
        // needs none; a view with DISTINCT or GROUP BY has no ROWID and answers ORA-01446.
        let end = pageEnd(limit: limit, offset: offset)
        let rowIDs = "SELECT ROWID \"tablepro_rid\" FROM \(source)\(filter)\(sort)"
        let numbered = "SELECT \"tablepro_rid\", ROWNUM \"tablepro_rn\" FROM (\(rowIDs)) WHERE ROWNUM <= \(end)"
        let join = "\"tablepro_t\".ROWID = \"tablepro_p\".\"tablepro_rid\" AND \"tablepro_p\".\"tablepro_rn\" > \(offset)"
        return "SELECT \"tablepro_t\".* FROM \(source) \"tablepro_t\", (\(numbered)) \"tablepro_p\" WHERE \(join) "
            + "ORDER BY \"tablepro_p\".\"tablepro_rn\""
    }

    // A `--` comment runs to the line break, so a statement or filter that may hold one ends on a line break before
    // anything is put after it. A line break is blank wherever it falls.
    private static func closed(_ sql: String) -> String {
        sql.contains("--") ? sql + "\n" : sql
    }

    // By code points, as the server tells names apart.
    private static func namedOnce(_ columns: [String]) -> [String] {
        var seen = Set<[Unicode.Scalar]>()
        return columns.filter { seen.insert(Array($0.unicodeScalars)).inserted }
    }

    private static func pageEnd(limit: Int, offset: Int) -> Int {
        let (end, overflow) = offset.addingReportingOverflow(limit)
        return overflow ? Int.max : end
    }

    private static func rowNumberAlias(avoiding columns: [String]) -> String {
        var alias = "tablepro_rn"
        var suffix = 1
        while columns.contains(alias) {
            suffix += 1
            alias = "tablepro_rn\(suffix)"
        }
        return alias
    }

    private static func quote(_ name: String) -> String {
        OracleSchemaQueries.quoteIdentifier(name)
    }
}
