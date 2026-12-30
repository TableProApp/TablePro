import Foundation
import Testing
import TableProModels
@testable import TableProMobile

struct RowInsertPlannerTests {
    private let columns = [
        ColumnInfo(name: "id", typeName: "integer", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
        ColumnInfo(name: "name", typeName: "text", ordinalPosition: 1),
        ColumnInfo(name: "note", typeName: "text", ordinalPosition: 2)
    ]

    private func ansiDriver() -> MockDatabaseDriver {
        MockDatabaseDriver()
    }

    private func backslashDriver() -> MockDatabaseDriver {
        let driver = MockDatabaseDriver()
        driver.usesBackslashEscaping = true
        return driver
    }

    @Test("builds an insert for known columns in table order")
    func buildsInsert() throws {
        let row = PayloadRow(values: ["name": .text("Ada"), "note": .text("hi")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO "people" ("name", "note") VALUES ('Ada', 'hi')"#])
    }

    // Oracle's own NLS_DATE_FORMAT refuses '2020-01-31 01:00:00' with ORA-01861.
    @Test("a new row, an edit and a delete write each value the way the driver spells its column's type")
    func columnTypesReachTheDriver() throws {
        let driver = MockDatabaseDriver()
        driver.typedLiteral = { value, type in
            switch type {
            case "DATE": "DATE<\(value)>"
            case "BINARY_DOUBLE": "\(value)d"
            default: nil
            }
        }
        let columns = [
            ColumnInfo(name: "day", typeName: "DATE", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
            ColumnInfo(name: "due", typeName: "DATE", ordinalPosition: 1),
            ColumnInfo(name: "note", typeName: "VARCHAR2", ordinalPosition: 2)
        ]
        let row = PayloadRow(values: ["day": .text("2020"), "due": .null, "note": .text("a")])
        #expect(try RowInsertPlanner.statements(
            table: "T", schema: nil, type: .oracle, driver: driver, columns: columns, rows: [row]
        ) == [#"INSERT INTO "T" ("day", "due", "note") VALUES (DATE<2020>, NULL, 'a')"#])
        #expect(SQLBuilder.buildUpdate(
            table: "T", schema: nil, type: .oracle, driver: driver, changes: [("due", "2021"), ("note", "b")],
            primaryKeys: [("day", "2020")], columns: columns
        ) == #"UPDATE "T" SET "due" = DATE<2021>, "note" = 'b' WHERE "day" = DATE<2020>"#)
        #expect(SQLBuilder.buildDelete(
            table: "T", schema: nil, type: .oracle, driver: driver, primaryKeys: [("day", "2020")], columns: columns
        ) == #"DELETE FROM "T" WHERE "day" = DATE<2020>"#)
        // Past the range of a NUMBER, which is what 1e200 on its own is.
        #expect(SQLBuilder.keyPredicate(
            [("size", "1e200")], columns: [ColumnInfo(name: "size", typeName: "BINARY_DOUBLE", ordinalPosition: 0)],
            type: .oracle, driver: driver
        ) == #""size" = 1e200d"#)
    }

    @Test("skips an empty primary key so the database can auto-generate it")
    func skipsEmptyPrimaryKey() throws {
        let row = PayloadRow(values: ["id": .text(""), "name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO "people" ("name") VALUES ('Ada')"#])
    }

    @Test("includes a provided primary key value")
    func includesProvidedPrimaryKey() throws {
        let row = PayloadRow(values: ["id": .text("5"), "name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO "people" ("id", "name") VALUES ('5', 'Ada')"#])
    }

    @Test("leaves out a SQL Server identity even when a value is supplied, but keeps a MySQL auto-increment value")
    func serverOwnedColumnsAreNeverInserted() throws {
        let identity = ColumnInfo(
            name: "ID", typeName: "int", isNullable: false, ordinalPosition: 0,
            isAutoIncrement: true, rejectsWrittenValues: true
        )
        let name = ColumnInfo(name: "name", typeName: "nvarchar", ordinalPosition: 1)
        let row = PayloadRow(values: ["ID": .text("1890"), "name": .text("Ada")])
        let mssql = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mssql, driver: ansiDriver(), columns: [identity, name], rows: [row]
        )
        #expect(mssql.count == 1)
        #expect(!(mssql.first ?? "").contains("1890"))

        let autoIncrement = ColumnInfo(name: "ID", typeName: "int", isNullable: false, ordinalPosition: 0, isAutoIncrement: true)
        let mysql = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: ansiDriver(), columns: [autoIncrement, name], rows: [row]
        )
        #expect((mysql.first ?? "").contains("1890"))
    }

    @Test("A SQL Server insert names the window's database in front of the schema")
    func sqlServerInsertNamesTheDatabase() throws {
        let write = PlannedRowWrite.insert(
            table: "orders", schema: "dbo", database: "shop", type: .mssql, columns: columns,
            values: ["name": .text("Ada")]
        )

        let batch = try #require(try write.batch(on: ansiDriver()))

        #expect(batch.statements == ["INSERT INTO [shop].[dbo].[orders] ([name]) VALUES (N'Ada')"])
    }

    @Test("writes NULL for null values")
    func nullValue() throws {
        let row = PayloadRow(values: ["name": .text("Ada"), "note": .null])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO "people" ("name", "note") VALUES ('Ada', NULL)"#])
    }

    @Test("rejects a column that the table does not have")
    func unknownColumnThrows() throws {
        let row = PayloadRow(values: ["name": .text("Ada"), "missing": .text("x")])
        let driver = ansiDriver()
        #expect(throws: IntentDataError.self) {
            _ = try RowInsertPlanner.statements(
                table: "people", schema: nil, type: .postgresql, driver: driver, columns: columns, rows: [row]
            )
        }
    }

    @Test("throws when the table has no columns")
    func noColumnsThrows() throws {
        let row = PayloadRow(values: ["name": .text("Ada")])
        let driver = ansiDriver()
        #expect(throws: IntentDataError.self) {
            _ = try RowInsertPlanner.statements(
                table: "people", schema: nil, type: .postgresql, driver: driver, columns: [], rows: [row]
            )
        }
    }

    @Test("produces no statement for a row that only sets an empty primary key")
    func emptyRowProducesNoStatement() throws {
        let row = PayloadRow(values: ["id": .text("")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements.isEmpty)
    }

    @Test("escapes single quotes in values")
    func escapesQuotes() throws {
        let row = PayloadRow(values: ["name": .text("O'Hara")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO `people` (`name`) VALUES ('O''Hara')"#])
    }

    @Test("qualifies the table with the chosen schema so the row cannot land in the default one")
    func qualifiesWithSchema() throws {
        let row = PayloadRow(values: ["name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "events", schema: "reporting", type: .postgresql,
            driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO "reporting"."events" ("name") VALUES ('Ada')"#])
    }

    @Test("qualifies with SQL Server bracket quoting")
    func qualifiesWithSchemaOnSQLServer() throws {
        let row = PayloadRow(values: ["name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "events", schema: "sales", type: .mssql,
            driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == ["INSERT INTO [sales].[events] ([name]) VALUES (N'Ada')"])
    }

    @Test("leaves a backslash alone on a database that does not treat it as an escape")
    func keepsBackslashOnAnsiDialect() throws {
        let row = PayloadRow(values: ["name": .text(#"C:\Users\dat"#)])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO "people" ("name") VALUES ('C:\Users\dat')"#])
    }

    @Test("keeps a newline as a newline on a database that does not treat it as an escape")
    func keepsNewlineOnAnsiDialect() throws {
        let row = PayloadRow(values: ["name": .text("line1\nline2")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .sqlite, driver: ansiDriver(), columns: columns, rows: [row]
        )
        #expect(statements == ["INSERT INTO \"people\" (\"name\") VALUES ('line1\nline2')"])
    }

    @Test("still escapes backslashes on MySQL, where they are an escape character")
    func escapesBackslashOnMySQL() throws {
        let row = PayloadRow(values: ["name": .text(#"C:\Users\dat"#)])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(), columns: columns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO `people` (`name`) VALUES ('C:\\Users\\dat')"#])
    }

    // MARK: - Omitted Columns

    private let defaultsColumns = [
        ColumnInfo(
            name: "id", typeName: "integer", isPrimaryKey: true, isNullable: false,
            ordinalPosition: 0, isAutoIncrement: true
        ),
        ColumnInfo(
            name: "created_at", typeName: "datetime", isNullable: false,
            defaultValue: "CURRENT_TIMESTAMP", ordinalPosition: 1
        ),
        ColumnInfo(name: "name", typeName: "text", isNullable: false, ordinalPosition: 2),
        ColumnInfo(name: "doubled", typeName: "integer", ordinalPosition: 3, isGenerated: true)
    ]

    @Test("leaves an untouched column out so the database applies its default")
    func omitsUntouchedColumn() throws {
        let row = PayloadRow(values: ["name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(),
            columns: defaultsColumns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO `people` (`name`) VALUES ('Ada')"#])
    }

    @Test("never writes a generated column, even when a value is supplied")
    func dropsGeneratedColumn() throws {
        let row = PayloadRow(values: ["name": .text("Ada"), "doubled": .text("10")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(),
            columns: defaultsColumns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO `people` (`name`) VALUES ('Ada')"#])
    }

    @Test("keeps an explicit value written into an auto-increment column")
    func keepsExplicitAutoIncrementValue() throws {
        let row = PayloadRow(values: ["id": .text("42"), "name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(),
            columns: defaultsColumns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO `people` (`id`, `name`) VALUES ('42', 'Ada')"#])
    }

    @Test("writes NULL rather than omitting a column the user set to NULL")
    func nullIsNotOmission() throws {
        let row = PayloadRow(values: ["name": .null])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(),
            columns: defaultsColumns, rows: [row]
        )
        #expect(statements == [#"INSERT INTO `people` (`name`) VALUES (NULL)"#])
    }

    @Test("an all-default row uses the empty column list on MySQL")
    func allDefaultsOnMySQL() throws {
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(),
            columns: defaultsColumns, rows: [PayloadRow(values: [:])], allowAllDefaults: true
        )
        #expect(statements == [#"INSERT INTO `people` () VALUES ()"#])
    }

    @Test("an all-default row uses DEFAULT VALUES on PostgreSQL")
    func allDefaultsOnPostgres() throws {
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(),
            columns: defaultsColumns, rows: [PayloadRow(values: [:])], allowAllDefaults: true
        )
        #expect(statements == [#"INSERT INTO "people" DEFAULT VALUES"#])
    }

    @Test("an all-default row on Oracle names its first writable column, as the Mac writes it")
    func allDefaultsOnOracle() throws {
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .oracle, driver: ansiDriver(),
            columns: defaultsColumns, rows: [PayloadRow(values: [:])], allowAllDefaults: true
        )
        #expect(statements == [#"INSERT INTO "people" ("id") VALUES (DEFAULT)"#])
    }

    @Test("an Oracle row of only defaults names an always identity when no other column takes DEFAULT")
    func allDefaultsOnOracleIdentityOnly() throws {
        let columns = [
            ColumnInfo(name: "TOTAL", typeName: "NUMBER", ordinalPosition: 0, isGenerated: true),
            ColumnInfo(
                name: "ID", typeName: "NUMBER", isPrimaryKey: true, isNullable: false, ordinalPosition: 1,
                isAutoIncrement: true, rejectsWrittenValues: true
            )
        ]
        let statements = try RowInsertPlanner.statements(
            table: "T", schema: nil, type: .oracle, driver: ansiDriver(), columns: columns,
            rows: [PayloadRow(values: [:])], allowAllDefaults: true, dropsEmptyPrimaryKey: false
        )
        #expect(statements == [#"INSERT INTO "T" ("ID") VALUES (DEFAULT)"#])
    }

    @Test("a caller that distinguishes omission writes an explicitly empty primary key")
    func keepsExplicitEmptyPrimaryKey() throws {
        let row = PayloadRow(values: ["id": .text(""), "name": .text("Ada")])
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .postgresql, driver: ansiDriver(),
            columns: columns, rows: [row], dropsEmptyPrimaryKey: false
        )
        #expect(statements == [#"INSERT INTO "people" ("id", "name") VALUES ('', 'Ada')"#])
    }

    @Test("the Shortcuts path still produces nothing for a row that sets nothing")
    func allDefaultsStayOptOut() throws {
        let statements = try RowInsertPlanner.statements(
            table: "people", schema: nil, type: .mysql, driver: backslashDriver(),
            columns: defaultsColumns, rows: [PayloadRow(values: [:])]
        )
        #expect(statements.isEmpty)
    }
}
