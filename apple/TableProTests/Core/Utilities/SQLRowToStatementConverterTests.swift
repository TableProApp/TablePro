//
//  SQLRowToStatementConverterTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProAutocomplete
import TableProPluginKit
import Testing

@MainActor
struct SQLRowToStatementConverterTests {
    // MARK: - Test Dialect Helpers

    private static let mysqlDialect = SQLDialectDescriptor(
        identifierQuote: "`",
        keywords: [],
        functions: [],
        dataTypes: [],
        requiresBackslashEscaping: true
    )

    private static let postgresDialect = SQLDialectDescriptor(
        identifierQuote: "\"",
        keywords: [],
        functions: [],
        dataTypes: []
    )

    private static let mssqlDialect = SQLDialectDescriptor(
        identifierQuote: "[",
        keywords: [],
        functions: [],
        dataTypes: [],
        paginationStyle: .offsetFetch
    )

    private static let clickhouseDialect = SQLDialectDescriptor(
        identifierQuote: "`",
        keywords: [],
        functions: [],
        dataTypes: [],
        requiresBackslashEscaping: true
    )

    private static let duckdbDialect = SQLDialectDescriptor(
        identifierQuote: "\"",
        keywords: [],
        functions: [],
        dataTypes: []
    )

    // MARK: - Factory

    private func makeConverter(
        tableName: String = "users",
        columns: [String] = ["id", "name", "email"],
        primaryKeyColumn: String? = "id",
        databaseType: DatabaseType = .mysql,
        dialect: SQLDialectDescriptor? = Self.mysqlDialect
    ) throws -> SQLRowToStatementConverter {
        try SQLRowToStatementConverter(
            tableName: tableName,
            columns: columns,
            primaryKeyColumns: primaryKeyColumn.map { [$0] } ?? [],
            databaseType: databaseType,
            dialect: dialect
        )
    }

    private func plain(_ rows: [[PluginCellValue]]) -> [SQLRowToStatementConverter.SourceRow] {
        rows.map { SQLRowToStatementConverter.SourceRow(values: $0) }
    }

    // MARK: - Identifier case

    private func spelledConverter(_ policy: SQLIdentifierCase) throws -> SQLRowToStatementConverter {
        try SQLRowToStatementConverter(
            tableName: "MY_TABLE",
            columns: ["ID", "MixedCase", "ORDER"],
            primaryKeyColumns: ["ID"],
            databaseType: .snowflake,
            dialect: Self.postgresDialect,
            identifierSpelling: SQLIdentifierSpelling(
                rules: SQLIdentifierRules(folding: .upper, reservedWords: ["ORDER"]),
                policy: policy
            )
        )
    }

    @Test("A connection set to lowercase writes folded names bare and quotes the rest as stored")
    func lowercaseIdentifierCase() throws {
        let result = try spelledConverter(.lower).generateInserts(rows: plain([["1", "a", "b"]]))
        #expect(result == "INSERT INTO my_table (id, \"MixedCase\", \"ORDER\") VALUES ('1', 'a', 'b');")
    }

    @Test("As stored and match what I type keep every name quoted, as before")
    func storedIdentifierCaseQuotesEverything() throws {
        let expected = "INSERT INTO \"MY_TABLE\" (\"ID\", \"MixedCase\", \"ORDER\") VALUES ('1', 'a', 'b');"
        #expect(try spelledConverter(.asStored).generateInserts(rows: plain([["1", "a", "b"]])) == expected)
        #expect(try spelledConverter(.matchTyped).generateInserts(rows: plain([["1", "a", "b"]])) == expected)
    }

    // MARK: - INSERT Generation

    @Test("Single row produces one INSERT statement")
    func insertSingleRow() throws {
        let converter = try makeConverter()
        let result = converter.generateInserts(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', 'Alice', 'alice@example.com');")
    }

    @Test("Multiple rows are joined by newlines")
    func insertMultipleRows() throws {
        let converter = try makeConverter()
        let rows: [[PluginCellValue]] = [
            ["1", "Alice", "alice@example.com"],
            ["2", "Bob", "bob@example.com"]
        ]
        let result = converter.generateInserts(rows: plain(rows))
        let lines = result.components(separatedBy: "\n")
        #expect(lines.count == 2)
        #expect(lines[0] == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', 'Alice', 'alice@example.com');")
        #expect(lines[1] == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('2', 'Bob', 'bob@example.com');")
    }

    @Test("NULL values render as unquoted NULL")
    func insertNullValues() throws {
        let converter = try makeConverter()
        let result = converter.generateInserts(rows: plain([["1", nil, nil]]))
        #expect(result == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', NULL, NULL);")
    }

    @Test("Empty strings render as empty quoted string")
    func insertEmptyStrings() throws {
        let converter = try makeConverter()
        let result = converter.generateInserts(rows: plain([["1", "", ""]]))
        #expect(result == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', '', '');")
    }

    @Test("Single quotes in data are escaped as double single-quotes")
    func insertSpecialCharactersSingleQuotes() throws {
        let converter = try makeConverter()
        let result = converter.generateInserts(rows: plain([["1", "O'Brien", "o'brien@example.com"]]))
        #expect(result == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', 'O''Brien', 'o''brien@example.com');")
    }

    // MARK: - INSERT script

    @Test("A script writes one tuple a line, closing each statement at its row limit")
    func insertScriptBatchesRows() throws {
        let converter = try makeConverter(columns: ["id", "name"], dialect: Self.postgresDialect)
        let rows: [[PluginCellValue]] = [["1", "Ada"], ["2", .null], ["3", "O'Neil"]]

        let script = converter.insertScript(rows: rows, rowsPerStatement: 2)

        #expect(script == """
            INSERT INTO "users" ("id", "name") VALUES
              ('1', 'Ada'),
              ('2', NULL);
            INSERT INTO "users" ("id", "name") VALUES
              ('3', 'O''Neil');
            """)
    }

    @Test("An engine that takes one row a statement gets one INSERT a row")
    func insertScriptOneRowEach() throws {
        let converter = try makeConverter(columns: ["id"], dialect: Self.postgresDialect)

        #expect(converter.insertScript(rows: [["1"], ["2"]], rowsPerStatement: 1) == """
            INSERT INTO "users" ("id") VALUES ('1');
            INSERT INTO "users" ("id") VALUES ('2');
            """)
    }

    // MARK: - UPDATE Generation

    @Test("UPDATE with primary key excludes PK from SET and uses PK in WHERE")
    func updateWithPrimaryKey() throws {
        let converter = try makeConverter()
        let result = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "UPDATE `users` SET `name` = 'Alice', `email` = 'alice@example.com' WHERE `id` = '1';")
    }

    @Test("UPDATE without primary key uses all columns in SET and WHERE")
    func updateWithoutPrimaryKey() throws {
        let converter = try makeConverter(primaryKeyColumn: nil)
        let result = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "UPDATE `users` SET `id` = '1', `name` = 'Alice', `email` = 'alice@example.com' WHERE `id` = '1' AND `name` = 'Alice' AND `email` = 'alice@example.com';")
    }

    @Test("UPDATE without PK uses IS NULL in WHERE clause for NULL values")
    func updateNullValuesInWhereClauseNoPK() throws {
        let converter = try makeConverter(primaryKeyColumn: nil)
        let result = converter.generateUpdates(rows: plain([["1", nil, "alice@example.com"]]))
        #expect(result == "UPDATE `users` SET `id` = '1', `name` = NULL, `email` = 'alice@example.com' WHERE `id` = '1' AND `name` IS NULL AND `email` = 'alice@example.com';")
    }

    @Test("UPDATE writes nothing for a row whose key is NULL, which identifies no row")
    func updateNullPrimaryKeyValue() throws {
        let converter = try makeConverter()
        let result = converter.generateUpdates(rows: plain([[nil, "Alice", "alice@example.com"]]))
        #expect(result == "")
    }

    // MARK: - Database-Specific Quoting

    @Test("Without a driver's own form, the standard UPDATE is written")
    func clickhouseFallbackUsesStandardUpdate() throws {
        let converter = try makeConverter(databaseType: .clickhouse, dialect: Self.clickhouseDialect)
        let result = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "UPDATE `users` SET `name` = 'Alice', `email` = 'alice@example.com' WHERE `id` = '1';")
    }

    @Test("A driver's own UPDATE form is used, as ClickHouse's mutation")
    func driverUpdateFormIsUsed() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "users",
            columns: ["id", "name"],
            primaryKeyColumns: ["id"],
            databaseType: .clickhouse,
            dialect: Self.clickhouseDialect,
            rowUpdateStatement: { table, assignments, predicate in
                "ALTER TABLE \(table) UPDATE \(assignments) WHERE \(predicate) SETTINGS mutations_sync = 1"
            }
        )
        let result = converter.generateUpdates(rows: plain([["1", "Alice"], ["2", "Bob"]]))
        #expect(result == """
            ALTER TABLE `users` UPDATE `name` = 'Alice' WHERE `id` = '1' SETTINGS mutations_sync = 1;
            ALTER TABLE `users` UPDATE `name` = 'Bob' WHERE `id` = '2' SETTINGS mutations_sync = 1;
            """)
    }

    @Test("Where rows share the key, the row is found by every column and the unchanged key stays out of SET")
    func repeatingKeyMatchesTheWholeRow() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "events",
            columns: ["d", "id", "doc"],
            primaryKeyColumns: ["d"],
            databaseType: .clickhouse,
            rowMatchPolicy: RowMatchPolicy(textColumns: ["doc"]),
            dialect: Self.clickhouseDialect,
            rowUpdateStatement: { table, assignments, predicate in
                "ALTER TABLE \(table) UPDATE \(assignments) WHERE \(predicate) SETTINGS mutations_sync = 1"
            },
            matchesEveryColumn: true
        )
        let result = converter.generateUpdates(rows: plain([["2026-01-01", "1", "{}"]]))
        #expect(result == """
            ALTER TABLE `events` UPDATE `id` = '1', `doc` = '{}' WHERE `d` = '2026-01-01' AND `id` = '1' AND CONCAT(`doc`) = '{}' \
            SETTINGS mutations_sync = 1;
            """)
    }

    // The `N` is not decoration: a plain `'…'` is a `varchar` literal, so pasting these
    // statements into a database with a non-Unicode collation stores `?` for every character
    // outside its code page, whatever the column type is.
    @Test("MSSQL uses bracket quoting and N-prefixed literals")
    func mssqlUsesBracketQuoting() throws {
        let converter = try makeConverter(databaseType: .mssql, dialect: Self.mssqlDialect)
        let result = converter.generateInserts(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "INSERT INTO [users] ([id], [name], [email]) VALUES (N'1', N'Alice', N'alice@example.com');")
    }

    @Test("MSSQL: non-Latin text survives a copied INSERT and UPDATE")
    func mssqlKeepsNonLatinText() throws {
        let converter = try makeConverter(databaseType: .mssql, dialect: Self.mssqlDialect)
        let inserts = converter.generateInserts(rows: plain([["1", "日本語", "a@b.c"]]))
        #expect(inserts.contains("N'日本語'"))
        let updates = converter.generateUpdates(rows: plain([["1", "日本語", "a@b.c"]]))
        #expect(updates.contains("[name] = N'日本語'"))
        #expect(updates.contains("WHERE [id] = N'1'"))
    }

    @Test("MSSQL: no UPDATE matches on, or writes back, a value holding U+FFFD")
    func mssqlReplacementCharacterNamesNoRow() throws {
        let keyed = try makeConverter(databaseType: .mssql, dialect: Self.mssqlDialect)
        #expect(keyed.generateUpdates(rows: plain([["A\u{FFFD}\u{0301}B", "Alice", "a@b.c"]])) == "")
        let keyless = try makeConverter(primaryKeyColumn: nil, databaseType: .mssql, dialect: Self.mssqlDialect)
        #expect(keyless.generateUpdates(rows: plain([["1", "A\u{FFFD}", "a@b.c"]])) == "")
        #expect(keyed.generateUpdates(rows: plain([["1", "Alice\u{FFFD}", "a@b.c"]])) == "")
        let postgres = try makeConverter(databaseType: .postgresql, dialect: nil)
        #expect(postgres.generateUpdates(rows: plain([["A\u{FFFD}", "Alice", "a@b.c"]])).contains("WHERE"))
    }

    @Test("MSSQL: Copy as INSERT keeps U+FFFD as read and says first how many values hold it")
    func mssqlInsertCountsReplacementCharacters() throws {
        let rows = plain([["1", "a\u{FFFD}b", "\u{FFFD}"], ["2", "Alice", "a@b.c"]])
        let mssql = try makeConverter(databaseType: .mssql, dialect: Self.mssqlDialect).generateInserts(rows: rows)
        let lines = mssql.components(separatedBy: "\n")
        #expect(lines.first == "-- " + UnreadableTextTally.warning(count: 2))
        #expect(lines.count == 3)
        #expect(lines[1].contains("N'a\u{FFFD}b'"))

        let postgres = try makeConverter(databaseType: .postgresql, dialect: Self.postgresDialect).generateInserts(rows: rows)
        #expect(postgres.hasPrefix("INSERT INTO"))
    }

    @Test("MSSQL: a staged expression or a defaulted cell holding U+FFFD is not counted")
    func mssqlInsertCountsOnlyServerText() throws {
        let converter = try makeConverter(databaseType: .mssql, dialect: Self.mssqlDialect)
        let row = SQLRowToStatementConverter.SourceRow(
            values: ["1", "a\u{FFFD}", "b\u{FFFD}"], defaultedColumns: [1], expressionColumns: [1, 2]
        )
        #expect(converter.generateInserts(rows: [row]).hasPrefix("INSERT INTO"))
    }

    @Test("PostgreSQL uses double-quote quoting")
    func postgresqlUsesDoubleQuoteQuoting() throws {
        let converter = try makeConverter(databaseType: .postgresql, dialect: Self.postgresDialect)
        let result = converter.generateInserts(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "INSERT INTO \"users\" (\"id\", \"name\", \"email\") VALUES ('1', 'Alice', 'alice@example.com');")
    }

    @Test("MySQL uses backtick quoting")
    func mysqlUsesBacktickQuoting() throws {
        let converter = try makeConverter(databaseType: .mysql)
        let result = converter.generateInserts(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', 'Alice', 'alice@example.com');")
    }

    @Test("DuckDB uses double-quote quoting and standard UPDATE syntax")
    func duckdbUsesDoubleQuoteAndStandardUpdate() throws {
        let converter = try makeConverter(databaseType: .duckdb, dialect: Self.duckdbDialect)
        let insert = converter.generateInserts(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(insert == "INSERT INTO \"users\" (\"id\", \"name\", \"email\") VALUES ('1', 'Alice', 'alice@example.com');")
        let update = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(update == "UPDATE \"users\" SET \"name\" = 'Alice', \"email\" = 'alice@example.com' WHERE \"id\" = '1';")
    }

    @Test("MySQL escapes backslashes in values")
    func mysqlBackslashEscaping() throws {
        let converter = try makeConverter(databaseType: .mysql)
        let result = converter.generateInserts(rows: plain([["1", "C:\\Users\\test", "a@b.com"]]))
        #expect(result == "INSERT INTO `users` (`id`, `name`, `email`) VALUES ('1', 'C:\\\\Users\\\\test', 'a@b.com');")
    }

    @Test("PostgreSQL does not escape backslashes")
    func postgresqlNoBackslashEscaping() throws {
        let converter = try makeConverter(databaseType: .postgresql, dialect: Self.postgresDialect)
        let result = converter.generateInserts(rows: plain([["1", "C:\\Users\\test", "a@b.com"]]))
        #expect(result == "INSERT INTO \"users\" (\"id\", \"name\", \"email\") VALUES ('1', 'C:\\Users\\test', 'a@b.com');")
    }

    @Test("UPDATE writes nothing when a declared key column is missing, as the save does")
    func updatePkNotInColumnsWritesNothing() throws {
        let converter = try makeConverter(
            columns: ["name", "email"],
            primaryKeyColumn: "id",
            databaseType: .mysql
        )
        let result = converter.generateUpdates(rows: plain([["Alice", "alice@example.com"]]))
        #expect(result == "")
    }

    @Test("UPDATE restricts SET to settable columns and keys WHERE on the primary key")
    func updateSettableColumnsRestrictsSetClause() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "users",
            columns: ["id", "name", "email"],
            primaryKeyColumns: ["id"],
            databaseType: .mysql,
            settableColumns: ["email"],
            dialect: Self.mysqlDialect
        )
        let result = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "UPDATE `users` SET `email` = 'alice@example.com' WHERE `id` = '1';")
    }

    @Test("UPDATE without a primary key keeps the full row in WHERE while restricting SET")
    func updateSettableColumnsNoPrimaryKeyKeepsFullRowWhere() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "users",
            columns: ["id", "name", "email"],
            primaryKeyColumns: [],
            databaseType: .mysql,
            settableColumns: ["email"],
            dialect: Self.mysqlDialect
        )
        let result = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "UPDATE `users` SET `email` = 'alice@example.com' WHERE `id` = '1' AND `name` = 'Alice' AND `email` = 'alice@example.com';")
    }

    @Test("UPDATE emits no statement when only the primary key is settable")
    func updateSettableColumnsPrimaryKeyOnlyEmitsNothing() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "users",
            columns: ["id", "name", "email"],
            primaryKeyColumns: ["id"],
            databaseType: .mysql,
            settableColumns: ["id"],
            dialect: Self.mysqlDialect
        )
        let result = converter.generateUpdates(rows: plain([["1", "Alice", "alice@example.com"]]))
        #expect(result == "")
    }

    // MARK: - Edge Cases

    @Test("Empty rows input returns empty string")
    func emptyRowsReturnsEmptyString() throws {
        let converter = try makeConverter()
        #expect(converter.generateInserts(rows: plain([])) == "")
        #expect(converter.generateUpdates(rows: plain([])) == "")
    }

    @Test("Every row gets its INSERT and its UPDATE, however many there are")
    func everyRowIsWritten() throws {
        let converter = try makeConverter(
            columns: ["id", "name"],
            primaryKeyColumn: "id"
        )
        let rows: [[PluginCellValue]] = (1...50_001).map { i in [.text("\(i)"), .text("name\(i)")] }
        #expect(converter.generateInserts(rows: plain(rows)).components(separatedBy: "\n").count == 50_001)
        #expect(converter.generateUpdates(rows: plain(rows)).components(separatedBy: "\n").count == 50_001)
    }

    // `'\x…'::bytea` reads its backslash by `standard_conforming_strings`; `decode` means the same bytes either way.
    @Test("PostgreSQL: binary cell decodes hex in INSERT")
    func postgresBinaryInsertDecodesHex() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "documents",
            columns: ["id", "payload"],
            primaryKeyColumns: ["id"],
            databaseType: .postgresql,
            quoteIdentifier: { "\"\($0)\"" },
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
        let bytes = Data([0xD3, 0x8C, 0xE5, 0x66])
        let result = converter.generateInserts(rows: plain([[.text("1"), .bytes(bytes)]]))
        #expect(result.contains("decode('D38CE566', 'hex')"))
        #expect(!result.contains("NULL"))
    }

    // DuckDB reads `X'…'` as the text `x…` and Oracle has no such literal.
    @Test("DuckDB and Oracle binary cells use their own hex functions in INSERT", arguments: [
        (DatabaseType.duckdb, "unhex('CAFE')"), (DatabaseType.oracle, "HEXTORAW('CAFE')"),
    ])
    func binaryInsertUsesTheEnginesHexFunction(databaseType: DatabaseType, literal: String) throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "documents",
            columns: ["id", "payload"],
            primaryKeyColumns: ["id"],
            databaseType: databaseType,
            quoteIdentifier: { "\"\($0)\"" },
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
        let result = converter.generateInserts(rows: plain([[.text("1"), .bytes(Data([0xCA, 0xFE]))]]))
        #expect(result.contains(literal))
        #expect(!result.contains("X'CAFE'"))
    }

    @Test("MySQL: binary cell renders as X'...' literal in INSERT")
    func mysqlBinaryInsertEmitsXLiteral() throws {
        let converter = try makeConverter(
            tableName: "documents",
            columns: ["id", "payload"],
            primaryKeyColumn: "id"
        )
        let bytes = Data([0xDE, 0xAD, 0xBE, 0xEF])
        let result = converter.generateInserts(rows: plain([[.text("1"), .bytes(bytes)]]))
        #expect(result.contains("X'DEADBEEF'"))
        #expect(!result.contains("NULL"))
    }

    @Test("MSSQL: binary cell renders as 0x... literal in INSERT")
    func mssqlBinaryInsertEmitsZeroXLiteral() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "documents",
            columns: ["id", "payload"],
            primaryKeyColumns: ["id"],
            databaseType: .mssql,
            quoteIdentifier: { "[\($0)]" },
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
        let bytes = Data([0xCA, 0xFE, 0xBA, 0xBE])
        let result = converter.generateInserts(rows: plain([[.text("1"), .bytes(bytes)]]))
        #expect(result.contains("0xCAFEBABE"))
        #expect(!result.contains("'CAFEBABE'"))
    }

    @Test("UPDATE with binary value emits hex literal in SET clause")
    func updateBinaryValueEmitsHexLiteral() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "documents",
            columns: ["id", "payload"],
            primaryKeyColumns: ["id"],
            databaseType: .postgresql,
            quoteIdentifier: { "\"\($0)\"" },
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
        let bytes = Data([0xAB, 0xCD])
        let result = converter.generateUpdates(rows: plain([[.text("42"), .bytes(bytes)]]))
        #expect(result.contains("\"payload\" = decode('ABCD', 'hex')"))
        #expect(result.contains("WHERE \"id\" = '42'"))
    }

    // MARK: - Columns the server owns, keys and the stored row

    private func mssqlConverter(
        columns: [String] = ["Comment", "ID", "Name"],
        primaryKeyColumns: [String] = [],
        schemaName: String? = nil,
        unwritableColumns: Set<String> = ["ID"],
        rowMatchPolicy: RowMatchPolicy = .none,
        settableColumns: [String]? = nil
    ) throws -> SQLRowToStatementConverter {
        try SQLRowToStatementConverter(
            tableName: "Enterprise_App_Approved",
            schemaName: schemaName,
            columns: columns,
            primaryKeyColumns: primaryKeyColumns,
            databaseType: .mssql,
            unwritableColumns: unwritableColumns,
            rowMatchPolicy: rowMatchPolicy,
            settableColumns: settableColumns,
            quoteIdentifier: { "[\($0)]" },
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
    }

    @Test
    func keylessUpdateLeavesAnIdentityColumnOutOfSetButMatchesOnIt() throws {
        let result = try mssqlConverter().generateUpdates(rows: plain([["Test", "1761", "APP_TEST"]]))
        #expect(result == "UPDATE [Enterprise_App_Approved] SET [Comment] = N'Test', [Name] = N'APP_TEST' WHERE [Comment] = N'Test' AND [ID] = N'1761' AND [Name] = N'APP_TEST';")
    }

    @Test
    func serverOwnedTextHoldingReplacementCharacterKeepsTheUpdate() throws {
        let converter = try mssqlConverter(
            columns: ["code", "ID", "Name"], primaryKeyColumns: ["code"], unwritableColumns: ["ID"]
        )
        let result = converter.generateUpdates(rows: plain([["a", "7\u{FFFD}", "Alice"]]))
        #expect(result == "UPDATE [Enterprise_App_Approved] SET [Name] = N'Alice' WHERE [code] = N'a';")
    }

    @Test
    func keyedUpdateLeavesAServerOwnedColumnOutOfSet() throws {
        let converter = try mssqlConverter(
            columns: ["code", "ID", "Name"], primaryKeyColumns: ["code"], unwritableColumns: ["ID"]
        )
        let result = converter.generateUpdates(rows: plain([["a", "7", "Alice"]]))
        #expect(result == "UPDATE [Enterprise_App_Approved] SET [Name] = N'Alice' WHERE [code] = N'a';")
    }

    @Test
    func insertLeavesServerOwnedAndDefaultMarkedColumnsOut() throws {
        let converter = try mssqlConverter(columns: ["ID", "Name", "Status"], unwritableColumns: ["ID"])
        let staged = SQLRowToStatementConverter.SourceRow(
            values: ["1761", "Alice", "__DEFAULT__"], isPendingInsert: true, defaultedColumns: [2]
        )
        #expect(converter.generateInserts(rows: [staged]) == "INSERT INTO [Enterprise_App_Approved] ([Name]) VALUES (N'Alice');")
    }

    @Test
    func insertOfOnlyServerFilledColumnsUsesDefaultValues() throws {
        let converter = try mssqlConverter(columns: ["ID", "Status"], unwritableColumns: ["ID"])
        let staged = SQLRowToStatementConverter.SourceRow(values: ["1761", "__DEFAULT__"], defaultedColumns: [1])
        #expect(converter.generateInserts(rows: [staged]) == "INSERT INTO [Enterprise_App_Approved] DEFAULT VALUES;")
    }

    @Test("An Oracle row of only server-filled columns names its identity with DEFAULT, never a virtual column")
    func oracleRowOfOnlyDefaultsNamesTheIdentity() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "T",
            columns: ["TOTAL", "ID"],
            primaryKeyColumns: ["ID"],
            databaseType: .oracle,
            unwritableColumns: ["TOTAL", "ID"],
            identityColumns: ["ID"],
            quoteIdentifier: { "\"\($0)\"" },
            escapeStringLiteral: { $0.replacingOccurrences(of: "'", with: "''") }
        )
        #expect(converter.generateInserts(rows: plain([["2", "1"]])) == "INSERT INTO \"T\" (\"ID\") VALUES (DEFAULT);")
    }

    @Test
    func updateAssignsDefaultForADefaultMarkedCell() throws {
        let converter = try mssqlConverter(columns: ["code", "Status"], primaryKeyColumns: ["code"], unwritableColumns: [])
        let staged = SQLRowToStatementConverter.SourceRow(values: ["a", "__DEFAULT__"], defaultedColumns: [1])
        #expect(converter.generateUpdates(rows: [staged]) == "UPDATE [Enterprise_App_Approved] SET [Status] = DEFAULT WHERE [code] = N'a';")
    }

    @Test
    func insertWritesAnExpressionCellAsTheSQL() throws {
        let converter = try mssqlConverter(columns: ["ID", "Name", "At"], unwritableColumns: ["ID"])
        let staged = SQLRowToStatementConverter.SourceRow(
            values: ["1761", "GETDATE()", "GETDATE()"], isPendingInsert: true, expressionColumns: [2]
        )
        #expect(
            converter.generateInserts(rows: [staged])
                == "INSERT INTO [Enterprise_App_Approved] ([Name], [At]) VALUES (N'GETDATE()', GETDATE());"
        )
    }

    @Test
    func updateWritesAnExpressionCellAsTheSQL() throws {
        let converter = try mssqlConverter(columns: ["code", "At"], primaryKeyColumns: ["code"], unwritableColumns: [])
        let staged = SQLRowToStatementConverter.SourceRow(values: ["a", "SYSDATETIME()"], expressionColumns: [1])
        #expect(
            converter.generateUpdates(rows: [staged])
                == "UPDATE [Enterprise_App_Approved] SET [At] = SYSDATETIME() WHERE [code] = N'a';"
        )
    }

    @Test
    func aKeySetToAnExpressionThatSpellsItsStoredTextIsAssigned() throws {
        let converter = try mssqlConverter(columns: ["At"], primaryKeyColumns: ["At"], unwritableColumns: [])
        let staged = SQLRowToStatementConverter.SourceRow(
            values: ["SYSDATETIME()"], storedValues: ["SYSDATETIME()"], expressionColumns: [0]
        )
        #expect(
            converter.generateUpdates(rows: [staged])
                == "UPDATE [Enterprise_App_Approved] SET [At] = SYSDATETIME() WHERE [At] = N'SYSDATETIME()';"
        )
    }

    @Test
    func anExpressionCellOutsideTheVocabularyIsQuoted() throws {
        let converter = try mssqlConverter(columns: ["code", "At"], primaryKeyColumns: ["code"], unwritableColumns: [])
        let staged = SQLRowToStatementConverter.SourceRow(values: ["a", "1; DROP TABLE x"], expressionColumns: [1])
        #expect(
            converter.generateUpdates(rows: [staged])
                == "UPDATE [Enterprise_App_Approved] SET [At] = N'1; DROP TABLE x' WHERE [code] = N'a';"
        )
    }

    @Test
    func aStoredValueThatReadsLikeTheDefaultMarkerIsCopiedAsData() throws {
        let converter = try mssqlConverter(columns: ["code", "Status"], primaryKeyColumns: ["code"], unwritableColumns: [])
        let stored = plain([["a", "__DEFAULT__"]])
        #expect(converter.generateUpdates(rows: stored) == "UPDATE [Enterprise_App_Approved] SET [Status] = N'__DEFAULT__' WHERE [code] = N'a';")
        #expect(converter.generateInserts(rows: stored) == "INSERT INTO [Enterprise_App_Approved] ([code], [Status]) VALUES (N'a', N'__DEFAULT__');")
    }

    @Test
    func compositeKeyMatchesOnEveryKeyColumnAndAssignsNone() throws {
        let converter = try mssqlConverter(
            columns: ["order_id", "line_no", "qty"], primaryKeyColumns: ["order_id", "line_no"], unwritableColumns: []
        )
        let result = converter.generateUpdates(rows: plain([["5", "2", "3"]]))
        #expect(result == "UPDATE [Enterprise_App_Approved] SET [qty] = N'3' WHERE [order_id] = N'5' AND [line_no] = N'2';")
    }

    @Test
    func tableIsQualifiedWithItsSchema() throws {
        let converter = try mssqlConverter(schemaName: "sales")
        let result = converter.generateInserts(rows: plain([["Test", "1", "A"]]))
        #expect(result.hasPrefix("INSERT INTO [sales].[Enterprise_App_Approved] "))
    }

    @Test
    func whereComesFromTheStoredRowAndAnEditedKeyIsAssigned() throws {
        let converter = try mssqlConverter(columns: ["code", "Name"], primaryKeyColumns: ["code"], unwritableColumns: [])
        let edited = SQLRowToStatementConverter.SourceRow(
            values: [.text("B"), .text("Alice")], storedValues: [.text("A"), .text("Alice")]
        )
        let result = converter.generateUpdates(rows: [edited])
        #expect(result == "UPDATE [Enterprise_App_Approved] SET [code] = N'B', [Name] = N'Alice' WHERE [code] = N'A';")
    }

    @Test
    func keylessWhereUsesTheStoredValueOfAnEditedCell() throws {
        let edited = SQLRowToStatementConverter.SourceRow(
            values: [.text("Test2"), .text("1761"), .text("A")], storedValues: [.text("Test"), .text("1761"), .text("A")]
        )
        let result = try mssqlConverter().generateUpdates(rows: [edited])
        #expect(result.hasSuffix("WHERE [Comment] = N'Test' AND [ID] = N'1761' AND [Name] = N'A';"))
        #expect(result.contains("SET [Comment] = N'Test2'"))
    }

    @Test
    func aRowNotYetInTheTableWritesNoUpdate() throws {
        let pending = SQLRowToStatementConverter.SourceRow(values: [.text("x"), .null, .text("A")], isPendingInsert: true)
        #expect(try mssqlConverter().generateUpdates(rows: [pending]) == "")
    }

    @Test
    func keylessWhereCoversColumnsOutsideTheSettableOnes() throws {
        let converter = try mssqlConverter(settableColumns: ["Comment"])
        let result = converter.generateUpdates(rows: plain([["Test", "1761", "APP_TEST"]]))
        #expect(result == "UPDATE [Enterprise_App_Approved] SET [Comment] = N'Test' WHERE [Comment] = N'Test' AND [ID] = N'1761' AND [Name] = N'APP_TEST';")
    }

    @Test
    func keylessWhereCastsTheTypesSQLServerCannotCompare() throws {
        let converter = try mssqlConverter(
            columns: ["Notes", "Name"], unwritableColumns: [], rowMatchPolicy: RowMatchPolicy(textColumns: ["Notes"])
        )
        let result = converter.generateUpdates(rows: plain([["long text", "A"]]))
        #expect(result.contains("WHERE CAST([Notes] AS NVARCHAR(MAX)) = N'long text' AND [Name] = N'A';"))
    }

    @Test
    func keylessUpdateIsNotWrittenWhenAColumnCannotBeCompared() throws {
        let converter = try mssqlConverter(
            columns: ["Shape", "Name"], unwritableColumns: [], rowMatchPolicy: RowMatchPolicy(excludedColumns: ["Shape"])
        )
        #expect(converter.generateUpdates(rows: plain([["x", "A"]])) == "")
    }

    @Test
    func keyedUpdateIsWrittenWhateverThePolicyExcludes() throws {
        let converter = try mssqlConverter(
            columns: ["code", "Shape"], primaryKeyColumns: ["code"], unwritableColumns: [],
            rowMatchPolicy: RowMatchPolicy(excludedColumns: ["Shape"])
        )
        #expect(converter.generateUpdates(rows: plain([["a", "x"]])) == "UPDATE [Enterprise_App_Approved] SET [Shape] = N'x' WHERE [code] = N'a';")
    }

    @Test("A key the match cannot compare, such as a sql_variant, writes no UPDATE")
    func keyedUpdateIsNotWrittenWhenTheKeyCannotBeCompared() throws {
        let converter = try mssqlConverter(
            columns: ["id", "Name"], primaryKeyColumns: ["id"], unwritableColumns: [],
            rowMatchPolicy: RowMatchPolicy(excludedColumns: ["id"])
        )
        #expect(converter.generateUpdates(rows: plain([["1", "A"]])) == "")
    }

    @Test("KingbaseES copies binary INSERT and UPDATE values as bytea, including empty bytes")
    func kingbaseBinaryStatements() throws {
        let converter = try makeConverter(
            tableName: "documents", columns: ["id", "payload"],
            databaseType: .kingbasees, dialect: Self.postgresDialect
        )
        for data in [Data(), Data([0x00, 0xFF])] {
            let rows = plain([[.text("1"), .bytes(data)]])
            let hex = data.map { String(format: "%02X", $0) }.joined()
            #expect(converter.generateInserts(rows: rows).contains("'\\x\(hex)'::bytea"))
            #expect(converter.generateUpdates(rows: rows).contains("'\\x\(hex)'::bytea"))
        }
    }

    // X'..' is a bit-string literal, which a bytea column refuses.
    @Test("PGlite copies binary values as bytea, not as a bit string")
    func pgliteBinaryStatements() throws {
        let converter = try makeConverter(
            tableName: "documents", columns: ["id", "payload"],
            databaseType: .pglite, dialect: Self.postgresDialect
        )
        let rows = plain([[.text("1"), .bytes(Data([0xDE, 0xAD]))]])
        #expect(converter.generateInserts(rows: rows).contains("decode('DEAD', 'hex')"))
        #expect(converter.generateUpdates(rows: rows).contains("\"payload\" = decode('DEAD', 'hex')"))
        #expect(!converter.generateInserts(rows: rows).contains("X'DEAD'"))
    }

    // DM8 stores `X'DEAD'` as the integer 57005, and reads a bare `0x` as a syntax error.
    @Test("Dameng copies binary values as 0x constants, and an empty one as an empty string")
    func damengBinaryStatements() throws {
        let converter = try makeConverter(
            tableName: "documents", columns: ["id", "payload"],
            databaseType: .dameng, dialect: Self.postgresDialect
        )
        let rows = plain([[.text("1"), .bytes(Data([0xDE, 0xAD]))]])
        #expect(converter.generateInserts(rows: rows).contains("VALUES ('1', 0xDEAD)"))
        #expect(converter.generateUpdates(rows: rows).contains("\"payload\" = 0xDEAD"))
        #expect(!converter.generateInserts(rows: rows).contains("X'DEAD'"))

        let empty = plain([[.text("1"), .bytes(Data())]])
        #expect(converter.generateInserts(rows: empty).contains("VALUES ('1', '')"))
        #expect(converter.generateUpdates(rows: empty).contains("\"payload\" = ''"))
    }

    // MARK: - Values with a type of their own

    @Test("A value with a type of its own is written by the driver's literal, in INSERT and UPDATE")
    func typedValues() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "t", columns: ["id", "v"], primaryKeyColumns: ["id"], databaseType: .mssql,
            dialect: Self.mssqlDialect,
            typedLiteral: { value, type in value.asText == "x" ? nil : "\(type)(\(value.asText ?? ""))" }
        )
        func row(_ value: PluginCellValue, expressionColumns: Set<Int> = []) -> SQLRowToStatementConverter.SourceRow {
            SQLRowToStatementConverter.SourceRow(
                values: ["1", value], expressionColumns: expressionColumns, valueTypes: [1: "int"]
            )
        }
        #expect(converter.generateInserts(rows: [row("7")]) == "INSERT INTO [t] ([id], [v]) VALUES (N'1', int(7));")
        #expect(converter.generateInserts(rows: [row("x")]) == "INSERT INTO [t] ([id], [v]) VALUES (N'1', N'x');")
        #expect(converter.generateInserts(rows: [row("7", expressionColumns: [1])])
            == "INSERT INTO [t] ([id], [v]) VALUES (N'1', N'7');")
        #expect(converter.generateUpdates(rows: [row("7")]) == "UPDATE [t] SET [v] = int(7) WHERE [id] = N'1';")
    }

    @Test("A FLOAT read in full finds its row by the double the server compares")
    func wholeFloatsMatchAsDoubles() throws {
        let converter = try SQLRowToStatementConverter(
            tableName: "t",
            columns: ["ratio", "qty"],
            primaryKeyColumns: [],
            databaseType: .mysql,
            rowMatchPolicy: RowMatchPolicy(floatColumns: ["ratio"]),
            dialect: Self.mysqlDialect
        )
        let result = converter.generateUpdates(rows: plain([["3.1415927", "1"]]))
        #expect(result.contains("SET `ratio` = '3.1415927'"))
        #expect(result.contains("WHERE `ratio` = '3.1415927410125732'"))
    }

    // A session with Oracle's own NLS_DATE_FORMAT refuses '2020-01-31 01:00:00' with ORA-01861.
    private func typedConverter(
        keys: [String] = ["d"], rowMatchPolicy: RowMatchPolicy = .none
    ) throws -> SQLRowToStatementConverter {
        try SQLRowToStatementConverter(
            tableName: "t", columns: ["d", "n", "x"], columnTypeNames: ["TIMESTAMP(0)", "NUMBER", nil],
            primaryKeyColumns: keys, databaseType: .oracle, rowMatchPolicy: rowMatchPolicy,
            dialect: Self.postgresDialect,
            typedLiteral: { value, type in value.asText == "x" ? nil : "\(type)<\(value.asText ?? "")>" }
        )
    }

    @Test("The driver writes each value for its column's type, in INSERT, SET and both kinds of WHERE")
    func columnTypes() throws {
        let stored: [PluginCellValue] = ["2020", "1", "a"]
        #expect(try typedConverter().generateInserts(rows: plain([stored]))
            == "INSERT INTO \"t\" (\"d\", \"n\", \"x\") VALUES (TIMESTAMP(0)<2020>, NUMBER<1>, 'a');")
        #expect(try typedConverter().generateInserts(rows: plain([["x", nil, "a"]]))
            == "INSERT INTO \"t\" (\"d\", \"n\", \"x\") VALUES ('x', NULL, 'a');")
        #expect(try typedConverter().insertScript(rows: [stored], rowsPerStatement: 1)
            == "INSERT INTO \"t\" (\"d\", \"n\", \"x\") VALUES (TIMESTAMP(0)<2020>, NUMBER<1>, 'a');")

        let edited = SQLRowToStatementConverter.SourceRow(values: ["2021", "2", "a"], storedValues: stored)
        #expect(try typedConverter().generateUpdates(rows: [edited])
            == "UPDATE \"t\" SET \"d\" = TIMESTAMP(0)<2021>, \"n\" = NUMBER<2>, \"x\" = 'a' WHERE \"d\" = TIMESTAMP(0)<2020>;")
        #expect(try typedConverter(keys: []).generateUpdates(rows: [edited]).hasSuffix(
            "WHERE \"d\" = TIMESTAMP(0)<2020> AND \"n\" = NUMBER<1> AND \"x\" = 'a';"
        ))
    }

    @Test("A value's own type counts before its column's, and a column matched as text is compared with text")
    func columnTypesGiveWay() throws {
        let own = SQLRowToStatementConverter.SourceRow(values: ["2020", "1", "a"], valueTypes: [0: "DATE"])
        #expect(try typedConverter().generateInserts(rows: [own]).contains("VALUES (DATE<2020>, NUMBER<1>, 'a')"))
        #expect(try typedConverter(keys: [], rowMatchPolicy: RowMatchPolicy(textColumns: ["n"]))
            .generateUpdates(rows: plain([["2020", "1", "a"]]))
            .hasSuffix("WHERE \"d\" = TIMESTAMP(0)<2020> AND CONCAT(\"n\") = '1' AND \"x\" = 'a';"))
    }
}
