//
//  ChatQueryResultTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ChatQueryResultTests {
    @Test("A result set with rows previews its columns and cells as text")
    func rowsPreview() {
        let result = ChatQueryResult.decode(
            #"{"columns":["id","name"],"rows":[[1,"Ada"],[2,null]],"row_count":2,"rows_affected":0}"#
        )

        #expect(result == .rows(columns: ["id", "name"], rows: [["1", "Ada"], ["2", "NULL"]], total: 2, isTruncated: false))
        #expect(result.summary == "2 rows")
    }

    @Test("A named result set with no rows is an empty query, not a write")
    func emptyResultSet() {
        let result = ChatQueryResult.decode(#"{"columns":["id"],"rows":[],"row_count":0,"rows_affected":0}"#)

        #expect(result == .noRows)
    }

    @Test("A statement with no result set reports the rows it changed")
    func writeReportsRowsChanged() {
        let result = ChatQueryResult.decode(#"{"columns":[],"rows":[],"row_count":0,"rows_affected":3}"#)

        #expect(result == .completed(rowsAffected: 3))
        #expect(result.summary == "3 rows changed")
    }

    @Test("A reply that is not a result set is unreadable rather than empty")
    func proseIsUnreadable() {
        #expect(ChatQueryResult.decode("The table has 4 rows.") == .unreadable)
        #expect(ChatQueryResult.decode(#"{"columns":[],"rows":[[1]]}"#) == .unreadable)
    }

    @Test("The preview keeps the first rows and columns and the total of the whole reply")
    func previewIsBounded() {
        let columns = (0..<9).map { "\"c\($0)\"" }.joined(separator: ",")
        let row = "[" + (0..<9).map(String.init).joined(separator: ",") + "]"
        let rows = Array(repeating: row, count: 12).joined(separator: ",")
        let json = #"{"columns":[\#(columns)],"rows":[\#(rows)],"row_count":12,"is_truncated":true}"#

        guard case .rows(let shownColumns, let shownRows, let total, let isTruncated) = ChatQueryResult.decode(json) else {
            Issue.record("Expected rows")
            return
        }
        #expect(shownColumns.count == ChatQueryResult.previewColumnLimit)
        #expect(shownRows.count == ChatQueryResult.previewRowLimit)
        #expect(shownRows.allSatisfy { $0.count == ChatQueryResult.previewColumnLimit })
        #expect(total == 12)
        #expect(isTruncated)
    }
}
