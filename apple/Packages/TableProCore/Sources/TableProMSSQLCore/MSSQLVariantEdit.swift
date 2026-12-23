import Foundation

// Writes a new value into a sql_variant that already holds one, as the type it holds. No client value carries that type,
// so the batch reads it from the row being edited, and a cast to a type known only then takes dynamic SQL. A value the
// type does not hold whole is stored as nvarchar, or varbinary for bytes, as a new row's is.
//
// A length, precision or scale grows when the value needs more, because a variant shows none of them. Without that,
// `longer` over an nvarchar(4) would be stored as `long` with no error.
public struct MSSQLVariantEdit: Equatable, Sendable {
    // The variable the UPDATE assigns to the column.
    public let variable: String

    // Holds `value` once, then `match` once, so placeholders in them keep that order.
    let preparation: String

    // `value` is the placeholder or literal for `text`, `match` the condition that finds the row. Nil when the text is
    // longer than a variant holds.
    public init?(text: String, value: String, column: String, table: String, match: String, position: Int) {
        guard text.utf16.count <= MSSQLVariantValue.maxCharacters else { return nil }
        self.init(
            branches: Self.branches(for: MSSQLVariantText(text)),
            storedAs: "NVARCHAR(\(MSSQLVariantValue.maxCharacters))",
            value: value, column: column, table: table, match: match, position: position
        )
    }

    public init?(byteCount: Int, value: String, column: String, table: String, match: String, position: Int) {
        guard byteCount <= MSSQLVariantValue.maxBytes else { return nil }
        let length = Self.digits(Self.larger("[bytes]", max(byteCount, 1)))
        // A binary longer than the value would add zero bytes to it.
        let branches = [
            "WHEN [base] = N'varbinary' "
                + "THEN N'CAST(CAST(@input AS varbinary(' + \(length) + N')) AS SQL_VARIANT)'",
            "WHEN [base] = N'binary' AND [bytes] <= \(byteCount) "
                + "THEN N'CAST(CAST(@input AS binary(\(byteCount))) AS SQL_VARIANT)'",
        ]
        self.init(
            branches: branches, storedAs: "VARBINARY(\(MSSQLVariantValue.maxBytes))",
            value: value, column: column, table: table, match: match, position: position
        )
    }

    // The batch that prepares each value and then runs `update`, the only statement whose count is reported.
    public static func batch(_ edits: [MSSQLVariantEdit], update: String) -> String {
        guard !edits.isEmpty else { return update }
        return "SET NOCOUNT ON; \(edits.map(\.preparation).joined(separator: " ")) SET NOCOUNT OFF; \(update)"
    }

    private init(
        branches: [String],
        storedAs type: String,
        value: String,
        column: String,
        table: String,
        match: String,
        position: Int
    ) {
        let input = "@__tablepro_input\(position)"
        let cast = "@__tablepro_cast\(position)"
        variable = "@__tablepro_variant\(position)"
        let held = "SELECT "
            + [("BaseType", "base", "NVARCHAR(128)"), ("Precision", "precision", "INT"), ("Scale", "scale", "INT"),
               ("MaxLength", "bytes", "INT"), ("Collation", "collation", "NVARCHAR(128)")]
            .map { "CAST(SQL_VARIANT_PROPERTY(\(column), '\($0.0)') AS \($0.2)) AS [\($0.1)]" }
            .joined(separator: ", ")
            + " FROM \(table) WHERE \(match)"
        // The server goes on to the UPDATE after most errors, so the THROW is what keeps a failed save from writing the row.
        preparation = [
            "DECLARE \(input) \(type) = \(value), \(variable) SQL_VARIANT, \(cast) NVARCHAR(2000);",
            "SET \(variable) = \(input);",
            "BEGIN TRY",
            "SET \(cast) = (SELECT TOP (1) CASE \(branches.joined(separator: " ")) END FROM (\(held)) AS [held]);",
            "IF \(cast) IS NOT NULL BEGIN",
            "SET \(cast) = N'SET @value = ISNULL(' + \(cast) + N', @value)';",
            "EXEC sp_executesql \(cast), N'@input \(type), @value SQL_VARIANT OUTPUT', \(input), \(variable) OUTPUT;",
            "END;",
            "END TRY BEGIN CATCH THROW; END CATCH;",
        ].joined(separator: " ")
    }

    // Each branch gives the SQL text of the cast into the type the row holds.
    private static func branches(for text: MSSQLVariantText) -> [String] {
        var branches: [String] = []
        if !text.fixedTypes.isEmpty {
            branches.append("WHEN [base] IN (\(list(text.fixedTypes))) "
                + "THEN N'CAST(TRY_CAST(@input AS ' + [base] + N') AS SQL_VARIANT)'")
        }
        if !text.languageReadTypes.isEmpty {
            // `yyyymmdd hh:mm:ss` reads alike in every language. A style would need TRY_CONVERT, which a database at
            // compatibility level 100 does not have.
            let digits = "LEFT(@input, \(text.withoutFractionZeros.utf16.count))"
            branches.append("WHEN [base] IN (\(list(text.languageReadTypes))) "
                + "THEN N'CAST(TRY_CAST(REPLACE(REPLACE(\(digits), N''-'', N''''), N''T'', N'' '') AS ' + [base] + N') AS SQL_VARIANT)'")
        }
        if let scaled = text.scaledType {
            branches.append("WHEN [base] = N'\(scaled.name)' "
                + "THEN \(tryCast("[base]", arguments: [larger("[scale]", scaled.fractionDigits)]))")
        }
        if let number = text.decimal {
            let scale = larger("[scale]", number.fractionDigits)
            let precision = "\(larger("[precision] - [scale]", number.integerDigits)) + \(scale)"
            branches.append("WHEN [base] IN (N'decimal', N'numeric') AND \(precision) <= 38 "
                + "THEN \(tryCast("[base]", arguments: [precision, scale]))")
        }
        return branches + characterBranches(for: text)
    }

    private static func characterBranches(for text: MSSQLVariantText) -> [String] {
        let units = max(text.text.utf16.count, 1)
        let unicode = larger("[bytes] / 2", units)
        // No code page takes more bytes for a character than UTF-8 does. A char is padded to its length, so it grows by
        // characters alone, and one that needs more bytes fails the comparison below.
        let narrow = larger("[bytes]", units)
        let widest = larger("[bytes]", min(max(text.text.utf8.count, 1), MSSQLVariantValue.maxBytes))
        return [
            "WHEN [base] IN (N'nchar', N'nvarchar') THEN \(collatedCast(length: unicode, checksCodePage: false))",
            "WHEN [base] = N'char' THEN \(collatedCast(length: narrow, checksCodePage: !text.isASCII))",
            "WHEN [base] = N'varchar' THEN \(collatedCast(length: widest, checksCodePage: !text.isASCII))",
        ]
    }

    // A cast keeps its input's collation, and with it the code page a char or varchar is stored in. A character that
    // page lacks becomes `?` with no error, so the value is read back and compared by code point. That comparison ignores
    // trailing spaces, so the bytes are counted too.
    private static func collatedCast(length: String, checksCodePage: Bool) -> String {
        let cast = "N'CAST(@input COLLATE ' + [collation] + N' AS ' + [base] + N'(' + \(digits(length)) + N'))"
        guard checksCodePage else { return "N'CAST(' + \(cast) AS SQL_VARIANT)'" }
        return "N'CASE WHEN CAST(' + \(cast) AS NVARCHAR(4000)) COLLATE Latin1_General_100_BIN2 = @input "
            + "AND DATALENGTH(CAST(@input COLLATE ' + [collation] + N' AS varchar(8000))) <= ' + \(digits(length)) + N' "
            + "THEN CAST(' + \(cast) AS SQL_VARIANT) END'"
    }

    private static func tryCast(_ type: String, arguments: [String]) -> String {
        "N'CAST(TRY_CAST(@input AS ' + \(type) + N'(' + \(arguments.map(digits).joined(separator: " + N',' + ")) + N')) AS SQL_VARIANT)'"
    }

    private static func digits(_ number: String) -> String {
        "CAST(\(number) AS NVARCHAR(10))"
    }

    private static func larger(_ expression: String, _ minimum: Int) -> String {
        "CASE WHEN \(expression) > \(minimum) THEN \(expression) ELSE \(minimum) END"
    }

    private static func list(_ types: [String]) -> String {
        types.map { "N'\($0)'" }.joined(separator: ", ")
    }
}
