import Foundation
import TableProMSSQLCore
import TableProSQLGrammar
import Testing

struct MSSQLVariantEditTests {
    private func batch(_ text: String) throws -> String {
        let edit = try #require(MSSQLVariantEdit(
            text: text, value: "?", column: "[v]", table: "[dbo].[t]", match: "[id] = ?", position: 1
        ))
        return MSSQLVariantEdit.batch([edit], update: "UPDATE [dbo].[t] SET [v] = \(edit.variable) WHERE [id] = ?")
    }

    @Test("The row's own type is read by its key, then the update assigns the prepared value")
    func readsTheRowsType() throws {
        let sql = try batch("42")
        #expect(sql.hasPrefix("SET NOCOUNT ON; DECLARE @__tablepro_input1 NVARCHAR(4000) = ?, @__tablepro_variant1 SQL_VARIANT"))
        #expect(sql.contains("SQL_VARIANT_PROPERTY([v], 'BaseType') AS NVARCHAR(128)) AS [base]"))
        #expect(sql.contains("FROM [dbo].[t] WHERE [id] = ?) AS [held]"))
        #expect(sql.hasSuffix(
            "SET NOCOUNT OFF; UPDATE [dbo].[t] SET [v] = @__tablepro_variant1 WHERE [id] = ?"
        ))
    }

    // The value, the key of the row read, the key of the row written.
    @Test("Every placeholder is bound, none of them inside a literal")
    func placeholdersKeepTheirOrder() throws {
        let bound = MSSQLParameterBatch.spExecuteSql(
            query: try batch("42"), parameters: [.text("42"), .text("7"), .text("7")]
        )
        #expect(bound.query.contains("NVARCHAR(4000) = @__tablepro_p1,"))
        #expect(bound.query.contains("WHERE [id] = @__tablepro_p2) AS [held]"))
        #expect(bound.query.hasSuffix("WHERE [id] = @__tablepro_p3"))
        #expect(!bound.query.contains("?"))
    }

    @Test("A text is offered only the types that hold it whole", arguments: [
        ("42", ["int", "bigint", "decimal", "money", "float", "nvarchar", "varchar"], ["bit", "date", "datetime", "uniqueidentifier"]),
        ("1", ["bit", "int"], ["date"]),
        ("5.25", ["money", "decimal", "real"], ["int", "bigint", "bit"]),
        ("1.23456", ["decimal", "float"], ["money", "int"]),
        ("1e5", ["float", "real"], ["int", "decimal", "money"]),
        ("1e400", ["nvarchar"], ["float", "real"]),
        ("300", ["smallint", "int"], ["tinyint"]),
        ("2147483648", ["bigint", "decimal"], ["int"]),
        ("0.1", ["float", "real", "money"], ["int"]),
        ("16777217", ["float", "int"], ["real"]),
        ("100000010", ["float", "int"], ["real"]),
        ("100000000000000100", ["bigint"], ["float", "real"]),
        ("9007199254740993", ["bigint", "decimal"], ["float", "real"]),
        ("922337203685477.5807", ["money", "decimal"], ["smallmoney", "float"]),
        ("", ["nvarchar", "char"], ["int", "float", "datetime", "bit"]),
        ("00123", ["nvarchar", "varchar"], ["int", "decimal", "money", "float"]),
        ("+5", ["nvarchar"], ["tinyint", "int", "decimal", "money", "float"]),
        ("-0.5", ["float", "money", "decimal"], ["int"]),
        ("1,5", ["nvarchar"], ["money", "decimal", "float"]),
        ("2026-10-20", ["date", "datetime", "smalldatetime", "datetime2"], ["time", "datetimeoffset", "int"]),
        ("2026-10-20 15:22:20.123", ["datetime", "datetime2"], ["date", "smalldatetime", "datetimeoffset", "time"]),
        ("2026-10-20 15:22:20.1234567", ["datetime2"], ["datetime"]),
        ("2026-10-20 23:59:59.999", ["datetime2"], ["datetime"]),
        ("2026-10-20 23:59:59.99", ["datetime2", "datetime"], ["smalldatetime"]),
        ("2026-10-20T15:22:20+05:30", ["datetimeoffset"], ["datetime2", "datetime"]),
        ("12:30:00", ["time"], ["datetime", "date"]),
        ("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11", ["uniqueidentifier", "nvarchar"], ["int"]),
        ("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11x", ["nvarchar"], ["uniqueidentifier"]),
    ])
    func offersOnlyWholeTypes(text: String, offered: [String], refused: [String]) throws {
        let sql = try batch(text)
        for type in offered { #expect(sql.contains("N'\(type)'"), "\(type)") }
        for type in refused { #expect(!sql.contains("N'\(type)'"), "\(type)") }
    }

    @Test("A length, precision or scale grows to hold the value and never shrinks")
    func growsToHoldTheValue() throws {
        let number = try batch("1234.567")
        #expect(number.contains("CASE WHEN [scale] > 3 THEN [scale] ELSE 3 END"))
        #expect(number.contains("CASE WHEN [precision] - [scale] > 4 THEN [precision] - [scale] ELSE 4 END"))
        #expect(try batch("longer").contains("CASE WHEN [bytes] / 2 > 6 THEN [bytes] / 2 ELSE 6 END"))
        #expect(try batch("15:22:20.1200000").contains("CASE WHEN [scale] > 2 THEN [scale] ELSE 2 END"))
    }

    // `yyyy-mm-dd` is read by the login's language, and TRY_CONVERT, which takes a style, needs compatibility level 110.
    @Test("A datetime is read alike in every language, without the fraction zeros it refuses")
    func datetimeText() throws {
        let sql = try batch("2026-10-20T15:22:20.1230000")
        #expect(sql.contains("TRY_CAST(REPLACE(REPLACE(LEFT(@input, 23), N''-'', N''''), N''T'', N'' '') AS ' + [base]"))
        #expect(!sql.contains("TRY_CONVERT"))
        #expect(try batch("2026-10-20 15:22:20.0000000").contains("LEFT(@input, 19)"))
        #expect(try batch("2026-10-20").contains("LEFT(@input, 10)"))
    }

    // The server runs the statement after a failed one, so the row would change under a save reported as failed.
    @Test("An error while the value is prepared stops the batch before the update")
    func stopsAtAnError() throws {
        #expect(try batch("42").contains("END TRY BEGIN CATCH THROW; END CATCH; SET NOCOUNT OFF; UPDATE"))
    }

    // A NULL joined to text is empty text in a session at SET CONCAT_NULL_YIELDS_NULL OFF.
    @Test("No branch taken is told from a NULL before any text is joined to it")
    func readsNoBranchBeforeJoining() throws {
        #expect(try batch("abc").contains(
            "IF @__tablepro_cast1 IS NOT NULL BEGIN SET @__tablepro_cast1 = N'SET @value = ISNULL(' + @__tablepro_cast1"
        ))
    }

    // `é` into a varchar whose code page lacks it is stored as `?` with no error.
    @Test("Text outside ASCII is read back before a char or varchar keeps it")
    func checksTheCodePage() throws {
        #expect(try batch("é").contains("COLLATE Latin1_General_100_BIN2 = @input AND DATALENGTH("))
        #expect(try !batch("e").contains("Latin1_General_100_BIN2"))
    }

    @Test("Bytes keep a varbinary, and a binary they fill")
    func bytes() throws {
        let edit = try #require(MSSQLVariantEdit(
            byteCount: 2, value: "?", column: "[v]", table: "[t]", match: "[id] = ?", position: 1
        ))
        let sql = MSSQLVariantEdit.batch([edit], update: "")
        #expect(sql.contains("VARBINARY(8000) = ?"))
        #expect(sql.contains("[base] = N'varbinary'"))
        #expect(sql.contains("[base] = N'binary' AND [bytes] <= 2"))
        #expect(!sql.contains("N'int'"))
    }

    @Test("A value longer than a variant holds is not prepared, since the declaration would cut it")
    func refusesTooLong() {
        #expect(MSSQLVariantEdit(
            text: String(repeating: "x", count: 4_001), value: "?", column: "[v]", table: "[t]", match: "1 = 1", position: 1
        ) == nil)
        #expect(MSSQLVariantEdit(
            byteCount: 8_001, value: "?", column: "[v]", table: "[t]", match: "1 = 1", position: 1
        ) == nil)
    }

    // The app refuses a grid save holding an UPDATE it reads as having no WHERE.
    @Test("The batch reads as one filtered update")
    func readsAsFiltered() throws {
        let grammar = SQLLexicalProfile.sqlServer
        #expect(SQLUnfilteredWrite.writes(in: try batch("42"), grammar: grammar).isEmpty)
        #expect(MSSQLVariantEdit.batch([], update: "UPDATE t SET a = 1 WHERE id = 1") == "UPDATE t SET a = 1 WHERE id = 1")
    }
}
