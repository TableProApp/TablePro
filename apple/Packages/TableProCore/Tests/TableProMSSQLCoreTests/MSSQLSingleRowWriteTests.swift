import Foundation
@testable import TableProMSSQLCore
import TableProSQLGrammar
import Testing

struct MSSQLSingleRowWriteTests {
    private static let sqlServer = SQLLexicalReadings.resolve(databaseTypeId: "SQL Server", declared: nil, session: nil)
        .execution

    @Test("A keyless update counts its match in the statement that writes and writes only one row")
    func update() {
        let sql = MSSQLSingleRowWrite.update(
            table: "[dbo].[items]", assignments: "[name] = ?", match: "[id] = ? AND [name] IS NULL", columns: ["id", "name"]
        )
        #expect(sql == "UPDATE [matched] SET [name] = ? FROM (SELECT *, COUNT(*) OVER () AS [tablepro_matches] "
            + "FROM [dbo].[items] WHERE [id] = ? AND [name] IS NULL) AS [matched] WHERE [matched].[tablepro_matches] = 1")
        #expect(!sql.contains("TOP"))
    }

    @Test("A keyless delete counts its match in the statement that deletes and deletes only one row")
    func delete() {
        let sql = MSSQLSingleRowWrite.delete(table: "[items]", match: "[id] = ?", columns: ["id"])
        #expect(sql == "DELETE [matched] FROM (SELECT *, COUNT(*) OVER () AS [tablepro_matches] FROM [items] "
            + "WHERE [id] = ?) AS [matched] WHERE [matched].[tablepro_matches] = 1")
    }

    // The placeholders bind in text order, so the match's stay after the assignments'.
    @Test("The assignments' placeholders come before the match's")
    func placeholderOrder() throws {
        let sql = MSSQLSingleRowWrite.update(table: "[t]", assignments: "[a] = ?", match: "[b] = ?", columns: ["a", "b"])
        let assignment = try #require(sql.range(of: "[a] = ?"))
        let match = try #require(sql.range(of: "[b] = ?"))
        #expect(assignment.lowerBound < match.lowerBound)
    }

    @Test("The count column never takes a name the table already has, in any case")
    func countColumnAvoidsTableColumns() {
        #expect(MSSQLSingleRowWrite.countColumn(avoiding: ["id"]) == "[tablepro_matches]")
        #expect(MSSQLSingleRowWrite.countColumn(avoiding: ["TablePro_Matches"]) == "[tablepro_matches_]")
    }

    // An accent, case, width or zero weight insensitive collation reads each of these as tablepro_matches.
    @Test("The count column passes over a name the collation may take as its own", arguments: [
        "táblepro_matches", "ＴＡＢＬＥＰＲＯ_ＭＡＴＣＨＥＳ", "tablepro\u{200B}_matches", "Tablepro_Matchés",
    ])
    func countColumnAvoidsCollationEquals(column: String) {
        #expect(MSSQLSingleRowWrite.countColumn(avoiding: [column]) == "[tablepro_matches_]")
    }

    @Test("The count column keeps going past every name it passed over")
    func countColumnAvoidsEverySuffix() {
        #expect(MSSQLSingleRowWrite.countColumn(avoiding: ["tablepro_matches", "tablepro_matches_"])
            == "[tablepro_matches__]")
        let sql = MSSQLSingleRowWrite.delete(table: "[t]", match: "[a] = ?", columns: ["tablepro_matches"])
        #expect(sql.contains("AS [tablepro_matches_] FROM") && sql.hasSuffix("[matched].[tablepro_matches_] = 1"))
    }

    // The host refuses a driver statement it reads as writing without a WHERE of its own.
    @Test("The host reads both statements as filtered")
    func readAsFiltered() {
        let update = MSSQLSingleRowWrite.update(table: "[t]", assignments: "[a] = ?", match: "[a] = ?", columns: ["a"])
        let delete = MSSQLSingleRowWrite.delete(table: "[t]", match: "[a] IS NULL", columns: ["a"])
        #expect(SQLUnfilteredWrite.writes(in: "SET NOCOUNT OFF; \(update)", grammar: Self.sqlServer).isEmpty)
        #expect(SQLUnfilteredWrite.writes(in: "SET NOCOUNT OFF; \(delete)", grammar: Self.sqlServer).isEmpty)
    }
}
