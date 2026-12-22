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
        let count = MSSQLSingleRowWrite.countColumn(for: ["id", "name"])
        #expect(sql == "UPDATE [matched] SET [name] = ? FROM (SELECT *, COUNT(*) OVER () AS \(count) "
            + "FROM [dbo].[items] WHERE [id] = ? AND [name] IS NULL) AS [matched] WHERE [matched].\(count) = 1")
        #expect(!sql.contains("TOP"))
    }

    @Test("A keyless delete counts its match in the statement that deletes and deletes only one row")
    func delete() {
        let sql = MSSQLSingleRowWrite.delete(table: "[items]", match: "[id] = ?", columns: ["id"])
        let count = MSSQLSingleRowWrite.countColumn(for: ["id"])
        #expect(sql == "DELETE [matched] FROM (SELECT *, COUNT(*) OVER () AS \(count) FROM [items] "
            + "WHERE [id] = ?) AS [matched] WHERE [matched].\(count) = 1")
    }

    // The placeholders bind in text order, so the match's stay after the assignments'.
    @Test("The assignments' placeholders come before the match's")
    func placeholderOrder() throws {
        let sql = MSSQLSingleRowWrite.update(table: "[t]", assignments: "[a] = ?", match: "[b] = ?", columns: ["a", "b"])
        let assignment = try #require(sql.range(of: "[a] = ?"))
        let match = try #require(sql.range(of: "[b] = ?"))
        #expect(assignment.lowerBound < match.lowerBound)
    }

    @Test("The count column is named for the table's columns, the same every time")
    func countColumnName() {
        let name = MSSQLSingleRowWrite.countColumn(for: ["id", "name"])
        #expect(name == MSSQLSingleRowWrite.countColumn(for: ["id", "name"]))
        #expect(name != MSSQLSingleRowWrite.countColumn(for: ["id", "names"]))
        #expect(name != MSSQLSingleRowWrite.countColumn(for: ["idn", "ame"]))
        let digest = name.dropFirst("[tablepro_matches_".count).dropLast()
        #expect(name.hasPrefix("[tablepro_matches_") && name.hasSuffix("]"))
        #expect(digest.count == 16 && digest.allSatisfy { $0.isHexDigit && !$0.isUppercase })
    }

    // A collation can read táblepro_matches, tabłepro_matches or a full width spelling as tablepro_matches.
    @Test("The count column takes no name a table column was given", arguments: [
        ["tablepro_matches"], ["táblepro_matches", "tabłepro_matches", "ＴＡＢＬＥＰＲＯ_ＭＡＴＣＨＥＳ"],
        (0...112).map { "tablepro_matches" + String(repeating: "_", count: $0) },
    ])
    func countColumnAvoidsTableColumns(columns: [String]) {
        let name = MSSQLSingleRowWrite.countColumn(for: columns)
        let bare = String(name.dropFirst().dropLast())
        let folding: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive, .widthInsensitive]
        #expect(!columns.contains { $0.compare(bare, options: folding) == .orderedSame })
        #expect(bare.count <= 128)
        let sql = MSSQLSingleRowWrite.delete(table: "[t]", match: "[a] = ?", columns: columns)
        #expect(sql.contains("AS \(name) FROM") && sql.hasSuffix("[matched].\(name) = 1"))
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
