import Foundation
@testable import TableProOracleCore
import Testing

struct OracleRowLimitTests {
    static let release11g = OracleServerRelease(major: 11, update: 2)
    static let release12c = OracleServerRelease(major: 12, update: 1)
    static let release23ai = OracleServerRelease(major: 23, update: 26)
    static let withClause: [OracleServerRelease?] = [release12c, release23ai]
    static let withoutClause: [OracleServerRelease?] = [release11g, nil]
    static let everyRelease: [OracleServerRelease?] = [release11g, release12c, release23ai, nil]

    private let sorted = #"SELECT * FROM "HR"."EMP" ORDER BY "NAME""#
    private let condition = #""ID" > 2"#
    private let order = #"ORDER BY "NAME" DESC"#

    // MARK: - Leading rows

    @Test("12.1 and later end the statement with FETCH FIRST", arguments: OracleRowLimitTests.withClause)
    func leadingRowsWithTheClause(release: OracleServerRelease?) {
        #expect(
            OracleRowLimit.leadingRows(of: sorted, limit: 50, release: release)
                == #"SELECT * FROM "HR"."EMP" ORDER BY "NAME" FETCH FIRST 50 ROWS ONLY"#
        )
    }

    // ROWNUM in the statement's own block counts rows before its ORDER BY.
    @Test("11g and an unknown release wrap the statement in a ROWNUM top-N", arguments: OracleRowLimitTests.withoutClause)
    func leadingRowsWithoutTheClause(release: OracleServerRelease?) {
        #expect(
            OracleRowLimit.leadingRows(of: sorted, limit: 50, release: release)
                == #"SELECT * FROM (SELECT * FROM "HR"."EMP" ORDER BY "NAME") WHERE ROWNUM <= 50"#
        )
    }

    @Test("A statement or filter ending in a -- comment ends on a line break before the limit", arguments: OracleRowLimitTests.everyRelease)
    func lineCommentEndsOnALineBreak(release: OracleServerRelease?) {
        let commented = #"SELECT * FROM "HR"."EMP" WHERE "ID" > 10 -- active rows"#
        let leading = OracleRowLimit.leadingRows(of: commented, limit: 5, release: release)
        #expect(leading.contains("-- active rows\n"))
        let later = OracleRowLimit.page(of: commented, columns: ["ID"], limit: 5, offset: 10, release: release)
        #expect(later?.contains("-- active rows\n") == true)
        let table = OracleRowLimit.tablePage(
            from: #""HR"."EMP""#, where: #""ID" > 10 -- active rows"#, orderBy: #"ORDER BY "ID""#,
            columns: ["ID"], limit: 5, offset: 10, release: release
        )
        #expect(table.contains("-- active rows\n ORDER BY"))
    }

    // A name the wrapped select list repeats fails with ORA-00918, so a caller aliases its columns.
    @Test("The 11g wrapper keeps the statement's own aliases")
    func leadingRowsKeepTheAliases() {
        let statement = #"SELECT "ID" AS "C1", "ID" AS "C2" FROM "HR"."EMP""#

        #expect(
            OracleRowLimit.leadingRows(of: statement, limit: 3, release: Self.release11g)
                == #"SELECT * FROM (SELECT "ID" AS "C1", "ID" AS "C2" FROM "HR"."EMP") WHERE ROWNUM <= 3"#
        )
    }

    // MARK: - Pages

    @Test("A first page is the leading rows, with columns or without", arguments: OracleRowLimitTests.everyRelease)
    func firstPageIsTheLeadingRows(release: OracleServerRelease?) {
        let leading = OracleRowLimit.leadingRows(of: sorted, limit: 50, release: release)

        #expect(OracleRowLimit.page(of: sorted, columns: ["ID", "NAME"], limit: 50, offset: 0, release: release) == leading)
        #expect(OracleRowLimit.page(of: sorted, columns: [], limit: 50, offset: 0, release: release) == leading)
    }

    @Test("12.1 and later page with OFFSET and FETCH NEXT, with columns or without", arguments: OracleRowLimitTests.withClause)
    func laterPageWithTheClause(release: OracleServerRelease?) {
        let expected = #"SELECT * FROM "HR"."EMP" ORDER BY "NAME" OFFSET 100 ROWS FETCH NEXT 50 ROWS ONLY"#

        #expect(OracleRowLimit.page(of: sorted, columns: ["ID", "NAME"], limit: 50, offset: 100, release: release) == expected)
        #expect(OracleRowLimit.page(of: sorted, columns: [], limit: 50, offset: 100, release: release) == expected)
    }

    @Test("11g numbers the rows, then projects the number away", arguments: OracleRowLimitTests.withoutClause)
    func laterPageWithoutTheClause(release: OracleServerRelease?) {
        let expected = #"SELECT "ID", "NAME" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" "#
            + #"FROM (SELECT * FROM "HR"."EMP" ORDER BY "NAME") "tablepro_page" WHERE ROWNUM <= 150) "#
            + #"WHERE "tablepro_rn" > 100 ORDER BY "tablepro_rn""#

        #expect(OracleRowLimit.page(of: sorted, columns: ["ID", "NAME"], limit: 50, offset: 100, release: release) == expected)
    }

    @Test("11g has no later page without the columns", arguments: OracleRowLimitTests.withoutClause)
    func laterPageWithoutColumns(release: OracleServerRelease?) {
        #expect(OracleRowLimit.page(of: sorted, columns: [], limit: 50, offset: 100, release: release) == nil)
    }

    @Test("A column name holding a double quote has it doubled")
    func columnNamesAreQuoted() {
        let expected = #"SELECT "A""B", "c" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" "#
            + #"FROM (SELECT * FROM "T") "tablepro_page" WHERE ROWNUM <= 20) WHERE "tablepro_rn" > 10 ORDER BY "tablepro_rn""#

        #expect(OracleRowLimit.page(of: #"SELECT * FROM "T""#, columns: [#"A"B"#, "c"], limit: 10, offset: 10, release: nil) == expected)
    }

    @Test("The row number takes another alias when a column already has its name")
    func rowNumberAvoidsAColumnName() {
        let expected = #"SELECT "ID", "tablepro_rn", "TABLEPRO_RN" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn2" "#
            + #"FROM (SELECT * FROM "T") "tablepro_page" WHERE ROWNUM <= 20) WHERE "tablepro_rn2" > 10 ORDER BY "tablepro_rn2""#
        let columns = ["ID", "tablepro_rn", "TABLEPRO_RN"]

        #expect(OracleRowLimit.page(of: #"SELECT * FROM "T""#, columns: columns, limit: 10, offset: 10, release: nil) == expected)
    }

    @Test("A page end past Int.max stops at Int.max")
    func pageEndStopsAtTheLargestInt() {
        let expected = #"SELECT "ID" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM (SELECT * FROM "T") "tablepro_page" "#
            + "WHERE ROWNUM <= \(Int.max)) "
            + #"WHERE "tablepro_rn" > 10 ORDER BY "tablepro_rn""#

        #expect(OracleRowLimit.page(of: #"SELECT * FROM "T""#, columns: ["ID"], limit: .max, offset: 10, release: nil) == expected)
    }

    // MARK: - Table pages

    @Test("A table page with no filter and no sort reads the whole source")
    func tablePageWithNoFilterOrSort() {
        #expect(
            tablePage(where: nil, orderBy: nil, columns: [], offset: 0, release: Self.release23ai)
                == #"SELECT * FROM "HR"."EMP" FETCH FIRST 50 ROWS ONLY"#
        )
        #expect(
            tablePage(where: nil, orderBy: nil, columns: [], offset: 0, release: nil)
                == #"SELECT * FROM (SELECT * FROM "HR"."EMP") WHERE ROWNUM <= 50"#
        )
    }

    @Test("The filter and the sort stay inside the limited statement")
    func tablePageFilterAndSort() {
        #expect(
            tablePage(where: condition, orderBy: order, columns: ["ID"], offset: 100, release: Self.release12c)
                == #"SELECT * FROM "HR"."EMP" WHERE "ID" > 2 ORDER BY "NAME" DESC OFFSET 100 ROWS FETCH NEXT 50 ROWS ONLY"#
        )
        #expect(
            tablePage(where: condition, orderBy: order, columns: [], offset: 0, release: Self.release23ai)
                == #"SELECT * FROM "HR"."EMP" WHERE "ID" > 2 ORDER BY "NAME" DESC FETCH FIRST 50 ROWS ONLY"#
        )
        #expect(
            tablePage(where: condition, orderBy: nil, columns: [], offset: 0, release: Self.release11g)
                == #"SELECT * FROM (SELECT * FROM "HR"."EMP" WHERE "ID" > 2) WHERE ROWNUM <= 50"#
        )
        #expect(
            tablePage(where: nil, orderBy: order, columns: [], offset: 0, release: nil)
                == #"SELECT * FROM (SELECT * FROM "HR"."EMP" ORDER BY "NAME" DESC) WHERE ROWNUM <= 50"#
        )
    }

    @Test("An empty filter or sort reads as none")
    func tablePageEmptyClauses() {
        #expect(
            tablePage(where: "", orderBy: "", columns: [], offset: 0, release: Self.release11g)
                == #"SELECT * FROM (SELECT * FROM "HR"."EMP") WHERE ROWNUM <= 50"#
        )
    }

    @Test("12.1 and later need no columns for a later table page", arguments: OracleRowLimitTests.withClause)
    func laterTablePageWithTheClause(release: OracleServerRelease?) {
        #expect(
            tablePage(where: nil, orderBy: nil, columns: [], offset: 100, release: release)
                == #"SELECT * FROM "HR"."EMP" OFFSET 100 ROWS FETCH NEXT 50 ROWS ONLY"#
        )
    }

    @Test("11g pages a table by the columns it is given", arguments: OracleRowLimitTests.withoutClause)
    func laterTablePageByColumns(release: OracleServerRelease?) {
        let expected = #"SELECT "ID", "NAME" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" "#
            + #"FROM (SELECT "ID", "NAME" FROM "HR"."EMP" WHERE "ID" > 2 ORDER BY "NAME" DESC) "tablepro_page" "#
            + #"WHERE ROWNUM <= 150) "#
            + #"WHERE "tablepro_rn" > 100 ORDER BY "tablepro_rn""#

        #expect(tablePage(where: condition, orderBy: order, columns: ["ID", "NAME"], offset: 100, release: release) == expected)
    }

    // A table with a quoted "tablepro_rn" column the page leaves out would answer ORA-00918 if the inner query read `*`.
    @Test("A later 11g page of some of the columns reads only those", arguments: OracleRowLimitTests.withoutClause)
    func laterTablePageReadsOnlyItsColumns(release: OracleServerRelease?) {
        let page = tablePage(where: nil, orderBy: order, columns: ["ID"], offset: 100, release: release)
        #expect(page.contains(#"FROM (SELECT "ID" FROM "HR"."EMP" ORDER BY "NAME" DESC) "tablepro_page""#))
        #expect(!page.contains("SELECT * FROM"))
    }

    @Test("11g reads the first page with *, whatever columns it is given", arguments: OracleRowLimitTests.withoutClause)
    func firstTablePageKeepsStar(release: OracleServerRelease?) {
        #expect(
            tablePage(where: nil, orderBy: order, columns: ["ID", "NAME"], offset: 0, release: release)
                == #"SELECT * FROM (SELECT * FROM "HR"."EMP" ORDER BY "NAME" DESC) WHERE ROWNUM <= 50"#
        )
    }

    @Test("A later 11g page reads a column given twice once and names it twice", arguments: OracleRowLimitTests.withoutClause)
    func repeatedColumnIsReadOnce(release: OracleServerRelease?) {
        let later = tablePage(where: nil, orderBy: order, columns: ["ID", "ID"], offset: 100, release: release)
        #expect(later.hasPrefix(
            #"SELECT "ID", "ID" FROM (SELECT "tablepro_page".*, ROWNUM "tablepro_rn" FROM (SELECT "ID" FROM "HR"."EMP" "#
        ))
    }

    @Test("12.1 and later read every page with *, which leaves out invisible columns", arguments: OracleRowLimitTests.withClause)
    func tablePageWithTheClauseKeepsStar(release: OracleServerRelease?) {
        #expect(
            tablePage(where: nil, orderBy: nil, columns: ["ID", "NAME"], offset: 0, release: release)
                == #"SELECT * FROM "HR"."EMP" FETCH FIRST 50 ROWS ONLY"#
        )
        #expect(
            tablePage(where: nil, orderBy: nil, columns: ["ID", "NAME"], offset: 100, release: release)
                == #"SELECT * FROM "HR"."EMP" OFFSET 100 ROWS FETCH NEXT 50 ROWS ONLY"#
        )
    }

    @Test("11g pages a table by its ROWIDs when it has no columns", arguments: OracleRowLimitTests.withoutClause)
    func laterTablePageByRowID(release: OracleServerRelease?) {
        let filtered = #"SELECT "tablepro_t".* FROM "HR"."EMP" "tablepro_t", (SELECT "tablepro_rid", ROWNUM "tablepro_rn" "#
            + #"FROM (SELECT ROWID "tablepro_rid" FROM "HR"."EMP" WHERE "ID" > 2 ORDER BY "NAME" DESC) WHERE ROWNUM <= 150) "tablepro_p" "#
            + #"WHERE "tablepro_t".ROWID = "tablepro_p"."tablepro_rid" AND "tablepro_p"."tablepro_rn" > 100 "#
            + #"ORDER BY "tablepro_p"."tablepro_rn""#
        let bare = #"SELECT "tablepro_t".* FROM "HR"."EMP" "tablepro_t", (SELECT "tablepro_rid", ROWNUM "tablepro_rn" "#
            + #"FROM (SELECT ROWID "tablepro_rid" FROM "HR"."EMP") WHERE ROWNUM <= 150) "tablepro_p" "#
            + #"WHERE "tablepro_t".ROWID = "tablepro_p"."tablepro_rid" AND "tablepro_p"."tablepro_rn" > 100 "#
            + #"ORDER BY "tablepro_p"."tablepro_rn""#

        #expect(tablePage(where: condition, orderBy: order, columns: [], offset: 100, release: release) == filtered)
        #expect(tablePage(where: nil, orderBy: nil, columns: [], offset: 100, release: release) == bare)
    }

    private func tablePage(
        where condition: String?,
        orderBy: String?,
        columns: [String],
        offset: Int,
        release: OracleServerRelease?
    ) -> String {
        OracleRowLimit.tablePage(
            from: #""HR"."EMP""#,
            where: condition,
            orderBy: orderBy,
            columns: columns,
            limit: 50,
            offset: offset,
            release: release
        )
    }
}
