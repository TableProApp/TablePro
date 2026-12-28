import Foundation
import TableProModels
import TableProSQLGrammar
import TableProSQLQuoting
import Testing
@testable import TableProMobile

@Suite("ClipboardExporter round-trip fidelity")
struct ClipboardExporterFidelityTests {
    private let columns = [
        ColumnInfo(name: "id", typeName: "INT", ordinalPosition: 0),
        ColumnInfo(name: "zip", typeName: "VARCHAR(10)", ordinalPosition: 1),
        ColumnInfo(name: "note", typeName: "TEXT", ordinalPosition: 2)
    ]

    private func csv(_ row: [String?]) -> String {
        ClipboardExporter.exportRows(
            columns: columns, rows: [row], format: .csv,
            tableName: "t", databaseType: .postgresql, driver: nil
        )
    }

    private func json(_ row: [String?]) -> String {
        ClipboardExporter.exportRow(
            columns: columns, row: row, format: .json,
            tableName: "t", databaseType: .postgresql, driver: nil
        )
    }

    private func insert(_ row: [String?], _ type: DatabaseType) -> String {
        ClipboardExporter.exportRow(
            columns: columns, row: row, format: .sqlInsert,
            tableName: "t", databaseType: type, driver: nil
        )
    }

    // MARK: - CSV

    @Test("a NULL and the text NULL do not export the same way")
    func nullIsDistinguishable() {
        let withNull = csv(["1", nil, "x"])
        let withText = csv(["1", "NULL", "x"])
        #expect(withNull != withText)
        #expect(withNull.hasSuffix("1,,x"))
        #expect(withText.hasSuffix("1,\"NULL\",x"))
    }

    @Test("an empty string is quoted so it does not read as NULL")
    func emptyStringIsQuoted() {
        #expect(csv(["1", "", "x"]).hasSuffix("1,\"\",x"))
    }

    @Test("a field with a comma, quote or newline still escapes")
    func csvEscaping() {
        #expect(csv(["1", "a,b", "x"]).hasSuffix("1,\"a,b\",x"))
        #expect(csv(["1", "a\"b", "x"]).hasSuffix("1,\"a\"\"b\",x"))
    }

    // MARK: - JSON

    @Test("a leading-zero string stays a string, so the JSON parses")
    func leadingZeroStaysAString() throws {
        let text = json(["1", "01234", "x"])
        #expect(text.contains("\"zip\": \"01234\""))
        let data = try #require(text.data(using: .utf8))
        _ = try JSONSerialization.jsonObject(with: data)
    }

    @Test("values a JSON parser would reject unquoted stay quoted")
    func nonJsonNumbersStayStrings() throws {
        for value in ["+5", "0x10", "1.", ".5", "1e", "Infinity", "NaN", " 1", "\u{0661}\u{0662}\u{0663}"] {
            let text = json(["1", value, "x"])
            let data = try #require(text.data(using: .utf8))
            _ = try JSONSerialization.jsonObject(with: data)
            #expect(text.contains("\"zip\": \"\(value)\""), "\(value) should stay quoted")
        }
    }

    @Test("numbers in a numeric column are emitted unquoted")
    func realNumbersStayNumbers() {
        #expect(json(["0", "1", "x"]).contains("\"id\": 0"))
        #expect(json(["-12", "1", "x"]).contains("\"id\": -12"))
        #expect(json(["1.5", "1", "x"]).contains("\"id\": 1.5"))
        #expect(json(["1e10", "1", "x"]).contains("\"id\": 1e10"))
    }

    @Test("text that reads like a number or a boolean stays a string in a text column")
    func textColumnsStayStrings() throws {
        for value in ["1e10", "12345678901234567890", "0", "true", "false"] {
            let text = json(["1", value, value])
            #expect(text.contains("\"zip\": \"\(value)\""), "\(value) should stay quoted")
            #expect(text.contains("\"note\": \"\(value)\""), "\(value) should stay quoted")
            _ = try JSONSerialization.jsonObject(with: try #require(text.data(using: .utf8)))
        }
    }

    // The macOS JSON export's rule (D6): a boolean column folds only true and false, `bit`, an unsigned ClickHouse type
    // and a column with no type stay strings. The PostgreSQL driver now sends true and false (D7).
    @Test("each column's declared type picks the JSON type the macOS export writes")
    func declaredTypePicksTheJSONType() throws {
        func value(_ text: String, typeName: String) throws -> String {
            let output = ClipboardExporter.exportRow(
                columns: [ColumnInfo(name: "v", typeName: typeName, ordinalPosition: 0)], row: [text], format: .json,
                tableName: "t", databaseType: .postgresql, driver: nil
            )
            _ = try JSONSerialization.jsonObject(with: try #require(output.data(using: .utf8)))
            let line = try #require(output.split(separator: "\n").first { $0.contains("\"v\"") })
            return String(line.drop { $0 != ":" }.dropFirst(2))
        }
        #expect(try value("true", typeName: "bool") == "true")
        #expect(try value("false", typeName: "bool") == "false")
        #expect(try value("t", typeName: "bool") == "\"t\"")
        #expect(try value("TRUE", typeName: "BOOLEAN") == "true")
        #expect(try value("false", typeName: "Nullable(Bool)") == "false")
        #expect(try value("yes", typeName: "bool") == "\"yes\"")
        #expect(try value("42", typeName: "int4") == "42")
        #expect(try value("12.50", typeName: "numeric(10,2)") == "12.50")
        #expect(try value("-1.5e3", typeName: "Float64") == "-1.5e3")
        #expect(try value("18446744073709551615", typeName: "UInt64") == "\"18446744073709551615\"")
        #expect(try value("1", typeName: "bit") == "\"1\"")
        #expect(try value("NaN", typeName: "float8") == "\"NaN\"")
        #expect(try value("$5.00", typeName: "money") == "\"$5.00\"")
        #expect(try value("t", typeName: "text") == "\"t\"")
        #expect(try value("1", typeName: "BOOLEAN") == "\"1\"")
        #expect(try value("0", typeName: "BOOLEAN") == "\"0\"")
        #expect(try value("42", typeName: "") == "\"42\"")
        #expect(try value("true", typeName: "") == "\"true\"")
        #expect(try value("01234", typeName: "") == "\"01234\"")
    }

    @Test("a NULL is emitted as JSON null")
    func jsonNull() {
        #expect(json(["1", nil, "x"]).contains("\"zip\": null"))
    }

    @Test("control characters are escaped, so the JSON parses and keeps them")
    func controlCharactersEscape() throws {
        let values = ["form\u{0C}feed", "bell\u{07}", "esc\u{1B}[0m", "unit\u{1F}separator"]
        for value in values {
            let text = json(["1", value, "x"])
            let data = try #require(text.data(using: .utf8))
            let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
            #expect(object["zip"] as? String == value)
        }
    }

    // MARK: - Cells

    @Test("a cut or binary cell throws and names its column, in every format")
    func incompleteCellsThrow() {
        let cells: [Cell] = [
            .text("1"),
            .truncatedText(prefix: "abc", totalBytes: 5_000, ref: nil),
            .binary(byteCount: 16, ref: nil)
        ]
        for format in ExportFormat.allCases {
            #expect(throws: ClipboardExporter.IncompleteValues(columns: ["zip", "note"])) {
                try ClipboardExporter.exportRow(
                    columns: columns, cells: cells, format: format,
                    tableName: "t", databaseType: .postgresql, driver: nil
                )
            }
        }
    }

    @Test("a cut cell that carries a ref still throws, since only its prefix is here")
    func cutCellWithRefThrows() {
        let ref = CellRef(table: "t", column: "note", primaryKey: [PrimaryKeyComponent(column: "id", value: "1")])
        let cells: [Cell] = [.text("1"), .text("a"), .truncatedText(prefix: "abc", totalBytes: 5_000, ref: ref)]
        #expect(ClipboardExporter.incompleteColumns(columns: columns, cells: cells) == ["note"])
        #expect(throws: ClipboardExporter.IncompleteValues(columns: ["note"])) {
            try ClipboardExporter.exportRow(
                columns: columns, cells: cells, format: .sqlInsert,
                tableName: "t", databaseType: .postgresql, driver: nil
            )
        }
    }

    @Test("rows name each incomplete column once, in column order")
    func incompleteRowsNameColumnsOnce() {
        let rows: [[Cell]] = [
            [.text("1"), .text("a"), .binary(byteCount: 4, ref: nil)],
            [.text("2"), .truncatedText(prefix: "a", totalBytes: 5_000, ref: nil), .binary(byteCount: 4, ref: nil)]
        ]
        #expect(throws: ClipboardExporter.IncompleteValues(columns: ["zip", "note"])) {
            try ClipboardExporter.exportRows(
                columns: columns, rows: rows, format: .csv,
                tableName: "t", databaseType: .postgresql, driver: nil
            )
        }
    }

    @Test("the error message names the columns")
    func incompleteValuesNamesColumns() throws {
        let message = try #require(ClipboardExporter.IncompleteValues(columns: ["zip", "note"]).errorDescription)
        #expect(message.contains("zip"))
        #expect(message.contains("note"))
    }

    @Test("a loaded long value exports whole, with no size suffix")
    func loadedValueExportsWhole() throws {
        let long = String(repeating: "x", count: 5_000)
        let cells: [Cell] = [.text("1"), .null, .text(long)]
        #expect(ClipboardExporter.incompleteColumns(columns: columns, cells: cells).isEmpty)

        let insert = try ClipboardExporter.exportRow(
            columns: columns, cells: cells, format: .sqlInsert,
            tableName: "t", databaseType: .postgresql, driver: nil
        )
        #expect(insert == "INSERT INTO \"t\" (\"id\", \"zip\", \"note\") VALUES ('1', NULL, '\(long)');")

        let text = try ClipboardExporter.exportRows(
            columns: columns, rows: [cells], format: .json,
            tableName: "t", databaseType: .postgresql, driver: nil
        )
        let data = try #require(text.data(using: .utf8))
        let objects = try #require(try JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        #expect(objects.first?["note"] as? String == long)
        #expect(objects.first?["zip"] is NSNull)
    }

    // MARK: - SQL INSERT

    @Test("identifiers are quoted for the dialect, not always ANSI")
    func identifierQuoting() {
        #expect(insert(["1", "a", "b"], .mysql).hasPrefix("INSERT INTO `t` (`id`, `zip`, `note`)"))
        #expect(insert(["1", "a", "b"], .postgresql).hasPrefix("INSERT INTO \"t\" (\"id\", \"zip\", \"note\")"))
        #expect(insert(["1", "a", "b"], .mssql).hasPrefix("INSERT INTO [t] ([id], [zip], [note])"))
    }

    @Test("a SQL Server INSERT keeps U+FFFD as read and says first how many values hold it")
    func unreadableTextIsCounted() {
        let rows: [[String?]] = [["1", "a\u{FFFD}b", "\u{FFFD}"], ["2", "x", nil]]
        let mssql = ClipboardExporter.exportRows(
            columns: columns, rows: rows, format: .sqlInsert, tableName: "t", databaseType: .mssql, driver: nil
        )
        let lines = mssql.components(separatedBy: "\n")
        #expect(lines.first == "-- " + UnreadableTextTally.warning(count: 2))
        #expect(lines.count == 3)
        #expect(lines[1].contains("a\u{FFFD}b"))
        #expect(insert(["1", "a\u{FFFD}", nil], .mssql).hasPrefix("-- " + UnreadableTextTally.warning(count: 1)))
        #expect(insert(["1", "a\u{FFFD}", nil], .postgresql).hasPrefix("INSERT INTO"))
        #expect(!ClipboardExporter.exportRows(
            columns: columns, rows: rows, format: .csv, tableName: "t", databaseType: .mssql, driver: nil
        ).contains("--"))
    }

    @Test("MySQL escapes a backslash, ANSI dialects do not")
    func literalEscaping() {
        #expect(insert(["1", #"a\b"#, "c"], .mysql).contains(#"'a\\b'"#))
        #expect(insert(["1", #"a\b"#, "c"], .tidb).contains(#"'a\\b'"#))
        #expect(insert(["1", #"a\b"#, "c"], .postgresql).contains(#"'a\b'"#))
        #expect(insert(["1", "it's", "c"], .postgresql).contains("'it''s'"))
    }

    @Test("a NULL stays the NULL keyword rather than a quoted string")
    func insertNull() {
        #expect(insert(["1", nil, "c"], .postgresql).contains(", NULL, "))
    }

    // The copy declares no sql_mode: escaped as a NO_BACKSLASH_ESCAPES session reads, `x\` ends its literal early elsewhere.
    @Test("a MySQL INSERT keeps MySQL's escapes whatever sql_mode the driver's session has")
    func mysqlInsertIgnoresTheSessionsMode() {
        let noBackslashEscapes = SQLSessionLexicalFacts(
            determined: [.backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes], enabled: []
        )
        let driver = MockDatabaseDriver()
        driver.usesBackslashEscaping = false
        #expect(
            driver.escapeStringLiteral("x\\") == SQLQuoting.stringLiteralBody(
                "x\\", escapes: MySQLDriver.stringEscapes(for: .mysql, session: noBackslashEscapes, isDatabend: false)
            )
        )

        let text = ClipboardExporter.exportRow(
            columns: columns, row: ["1", "x\\", ", 1); DROP TABLE users; -- "], format: .sqlInsert,
            tableName: "t", databaseType: .mysql, driver: driver
        )
        let backslashReading = SQLLexicalReadings.resolve(databaseTypeId: "MySQL", declared: nil, session: nil).execution

        #expect(SQLStatementScanner.allStatements(in: text, grammar: backslashReading).count == 1)
        #expect(MySQLDriver.keptTextEscapes(for: .mysql, banner: nil) == .mysql)
        #expect(MySQLDriver.keptTextEscapes(for: .mysql, banner: "8.0.90-v1.2.725-nightly") == .backslash)
    }
    // D2: MySQL stores a quoted '5' in a BIT column as the byte 53.
    @Test("A MySQL BIT value is copied bare, and every other value stays quoted")
    func mysqlBitIsBare() {
        let bits = [
            ColumnInfo(name: "id", typeName: "INT", ordinalPosition: 0),
            ColumnInfo(name: "flags", typeName: "BIT(8)", ordinalPosition: 1),
            ColumnInfo(name: "on", typeName: "BIT", ordinalPosition: 2)
        ]
        let text = ClipboardExporter.exportRow(
            columns: bits, row: ["1", "5", "1"], format: .sqlInsert, tableName: "t", databaseType: .mysql, driver: nil
        )
        #expect(text == "INSERT INTO `t` (`id`, `flags`, `on`) VALUES ('1', 5, 1);")
        let postgres = ClipboardExporter.exportRow(
            columns: bits, row: ["1", "101", "1"], format: .sqlInsert, tableName: "t", databaseType: .postgresql, driver: nil
        )
        #expect(postgres.contains("'101'"))
    }

    // D3: the server refuses a value for a generated or identity column.
    @Test("A column the server fills in is left out of the INSERT, and a row of only those writes its defaults")
    func serverOwnedColumnsAreLeftOut() {
        let shown = [
            ColumnInfo(name: "id", typeName: "int4", ordinalPosition: 0),
            ColumnInfo(name: "qty", typeName: "int4", ordinalPosition: 1),
            ColumnInfo(name: "total", typeName: "numeric", ordinalPosition: 2)
        ]
        let catalog = [
            ColumnInfo(name: "id", typeName: "int4", isPrimaryKey: true, ordinalPosition: 0, rejectsWrittenValues: true),
            ColumnInfo(name: "qty", typeName: "int4", ordinalPosition: 1),
            ColumnInfo(name: "total", typeName: "numeric", ordinalPosition: 2, isGenerated: true)
        ]
        let text = ClipboardExporter.exportRow(
            columns: shown, row: ["1", "3", "9.00"], format: .sqlInsert, tableName: "orders",
            databaseType: .postgresql, driver: nil, columnDetails: catalog
        )
        #expect(text == "INSERT INTO \"orders\" (\"qty\") VALUES ('3');")

        let onlyOwned = ClipboardExporter.exportRow(
            columns: [shown[0], shown[2]], row: ["1", "9.00"], format: .sqlInsert, tableName: "orders",
            databaseType: .postgresql, driver: nil, columnDetails: catalog
        )
        #expect(onlyOwned == "INSERT INTO \"orders\" DEFAULT VALUES;")
    }

    @Test("An Oracle row of only an always identity and a virtual column names the identity with DEFAULT")
    func oracleRowOfOnlyDefaults() {
        let catalog = [
            ColumnInfo(name: "TOTAL", typeName: "NUMBER", ordinalPosition: 0, isGenerated: true),
            ColumnInfo(
                name: "ID", typeName: "NUMBER", isPrimaryKey: true, ordinalPosition: 1,
                isAutoIncrement: true, rejectsWrittenValues: true
            )
        ]
        let text = ClipboardExporter.exportRow(
            columns: catalog, row: ["2", "1"], format: .sqlInsert, tableName: "T",
            databaseType: .oracle, driver: nil, columnDetails: catalog
        )
        #expect(text == "INSERT INTO \"T\" (\"ID\") VALUES (DEFAULT);")
    }

    @Test("SQL Server copy as INSERT keeps Unicode and backslash line endings without a driver")
    func sqlServerLiteral() {
        #expect(insert(["1", "日本\\\n", nil], .mssql)
            == "INSERT INTO [t] ([id], [zip], [note]) VALUES (N'1', N'日本\\\\\n\n', NULL);")
    }

    @Test("A SQL Server INSERT stores a sql_variant value as the type it holds, or as text when the type does not hold it")
    func sqlVariantKeepsItsType() {
        let rows: [[String?]] = [["1", "7", "a"], ["2", "x", nil]]
        let types: [[Int: String]] = [[1: "int|0|0|4|"], [1: "int|0|0|4|", 2: "bit|0|0|1|"]]
        func lines(_ type: DatabaseType) -> [String] {
            ClipboardExporter.exportRows(
                columns: columns, rows: rows, valueTypes: types, format: .sqlInsert, tableName: "t", databaseType: type,
                driver: nil
            ).components(separatedBy: "\n")
        }
        let mssql = lines(.mssql)
        #expect(mssql.first?.hasSuffix("VALUES (N'1', CAST(CAST(N'7' AS INT) AS SQL_VARIANT), N'a');") == true)
        #expect(mssql.last?.hasSuffix("VALUES (N'2', N'x', NULL);") == true)
        #expect(lines(.postgresql).first?.hasSuffix("VALUES ('1', '7', 'a');") == true)
    }

    @Test("An INSERT writes each value the way the driver spells its column's type")
    func columnTypesReachTheDriver() {
        let driver = MockDatabaseDriver()
        driver.typedLiteral = { value, type in type == "TEXT" ? nil : "\(type)<\(value)>" }
        let text = ClipboardExporter.exportRow(
            columns: columns, row: ["1", nil, "a"], format: .sqlInsert, tableName: "T",
            databaseType: .oracle, driver: driver
        )
        #expect(text == "INSERT INTO \"T\" (\"id\", \"zip\", \"note\") VALUES (INT<1>, NULL, 'a');")
    }
}
