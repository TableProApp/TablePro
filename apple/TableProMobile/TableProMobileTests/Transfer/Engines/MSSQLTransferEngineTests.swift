import Foundation
@testable import TableProMobile
import TableProModels
import TableProMSSQLCore
import TableProPluginKit
import Testing

struct MSSQLTransferEngineTests {
    @Test("Bound values go as sp_executesql parameters typed by their values, as the Mac binds them")
    func boundStatementUsesSpExecuteSql() throws {
        let sql = try MSSQLDriver.boundStatement(
            "INSERT INTO [dbo].[t] ([a], [b], [c]) VALUES (?, ?, ?)",
            parameters: [.text("it's"), .bytes(Data([0xAB, 0x01])), .null]
        )

        #expect(sql == "EXEC sp_executesql N'INSERT INTO [dbo].[t] ([a], [b], [c]) VALUES "
            + "(@__tablepro_p1, @__tablepro_p2, @__tablepro_p3)', "
            + "N'@__tablepro_p1 NVARCHAR(MAX), @__tablepro_p2 VARBINARY(MAX), @__tablepro_p3 NVARCHAR(MAX)', "
            + "@__tablepro_p1 = N'it''s', @__tablepro_p2 = 0xAB01, @__tablepro_p3 = NULL")
    }

    @Test("A value for a sql_variant column is bound as one")
    func boundVariant() throws {
        let sql = try MSSQLDriver.boundStatement(
            "INSERT INTO [t] ([id], [v]) VALUES (?, ?)", parameters: [.text("1"), .text("a")],
            typeNames: ["int", "sql_variant"]
        )
        #expect(sql.contains("N'@__tablepro_p1 NVARCHAR(MAX), @__tablepro_p2 SQL_VARIANT'"))
    }

    @Test("A statement with no values, or no placeholders, goes as it is")
    func unboundStatementIsUnchanged() throws {
        #expect(try MSSQLDriver.boundStatement("DELETE FROM [dbo].[t]", parameters: []) == "DELETE FROM [dbo].[t]")
        #expect(try MSSQLDriver.boundStatement("SELECT 1", parameters: [.text("x")]) == "SELECT 1")
    }

    private static let salesReplies: [String: [[PluginCellValue]]] = [
        MSSQLSchemaQueries.tables(schema: "sales"): [["orders", "BASE TABLE"], ["recent", "VIEW"]],
        MSSQLObjectQueries.routineList(schema: "sales"): [
            ["archive", "sales", "P ", "0", "0", "@before date", nil],
            ["total", "sales", "FN", "0", "0", "", "int"],
            ["concat_all", "sales", "AF", "0", "0", "@value nvarchar(4000)", "nvarchar"],
        ],
    ]

    private static func catalog(_ reads: RecordedCatalogReads) -> MSSQLMobileExportCatalog {
        MSSQLMobileExportCatalog(
            catalog: MSSQLExportCatalog(run: { try reads.result($0) }, currentSchema: "dbo"),
            script: ExportCatalogScript(databaseTypeId: DatabaseType.mssql.rawValue, session: nil)
        )
    }

    @Test("Tables, views and routines are listed under their schema, each routine with its kind")
    func listsObjects() async throws {
        let objects = try await Self.catalog(RecordedCatalogReads(Self.salesReplies))
            .exportObjects(database: "shop", schema: "sales")

        #expect(objects.map(\.name) == ["orders", "recent", "archive", "total", "concat_all"])
        #expect(objects.map(\.kind) == [.table, .view, .routine, .routine, .routine])
        #expect(objects.map(\.tableType) == ["table", "view", "procedure", "function", "function"])
        #expect(objects.allSatisfy { $0.databaseName == "sales" && $0.schema == "sales" })
    }

    @Test("An empty schema is the session's own, never a schema named \"\"")
    func emptySchemaIsCurrent() async throws {
        let reads = RecordedCatalogReads([MSSQLSchemaQueries.tables(schema: "dbo"): [["t", "BASE TABLE"]]])
        let objects = try await Self.catalog(reads).exportObjects(database: "shop", schema: "")

        #expect(objects.map(\.name) == ["t"])
        #expect(objects.first?.databaseName == "dbo")
        #expect(!reads.statements.contains(MSSQLSchemaQueries.tables(schema: "")))
    }

    @Test("A routine drops with its own verb, a CLR aggregate as one, never DROP ROUTINE")
    func routineDrops() async throws {
        let catalog = Self.catalog(RecordedCatalogReads(Self.salesReplies))
        let objects = try await catalog.exportObjects(database: "shop", schema: "sales")

        #expect(catalog.dropStatement(for: objects[2]) == "DROP PROCEDURE IF EXISTS [sales].[archive]")
        #expect(catalog.dropStatement(for: objects[3]) == "DROP FUNCTION IF EXISTS [sales].[total]")
        #expect(catalog.dropStatement(for: objects[4]) == "DROP AGGREGATE IF EXISTS [sales].[concat_all]")
        #expect(catalog.dropStatement(for: objects[0]) == nil)
        #expect(catalog.quoteIdentifier("a]b") == "[a]]b]")
        #expect(catalog.tableDDLIncludesForeignKeys)
    }

    @Test("A default the login isn't shown is not read as no default")
    func unreadDefaultIsShown() async throws {
        var row = [PluginCellValue](repeating: .null, count: MSSQLSchemaQueries.allColumnsTableNameIndex)
        row[0] = .text("state")
        row[1] = .text("int")
        row[17] = .text("1")
        let reads = RecordedCatalogReads([MSSQLSchemaQueries.columns(schema: "sales", table: "orders"): [row]])
        let columns = try await Self.catalog(reads).fetchColumns(table: "orders", databaseName: "sales")

        #expect(columns.map(\.defaultValue) == [MSSQLSchemaQueries.unreadDefault])
    }

    @Test("A table whose default the login isn't shown says so under its CREATE TABLE")
    func tableDDLNamesWhatIsLeftOut() async throws {
        let reads = RecordedCatalogReads([
            MSSQLSchemaQueries.columns(schema: "sales", table: "orders"): [["id", "int", nil, "10", "0", "NO"]],
            MSSQLSchemaQueries.partsNotShown(schema: "sales", table: "orders"): [["default of column", "id"]],
        ])
        let ddl = try await Self.catalog(reads).fetchTableDDL(table: "orders", databaseName: "sales")

        #expect(ddl.hasSuffix("\n-- Warning: the login can't read all of sales.orders, so this is left out: default of column id."))
    }

    // Restored by another user, a bare name created the procedure in that user's own schema.
    @Test("A dump's routine names its schema where the stored text left it out")
    func routineDDLNamesTheSchema() async throws {
        let replies = Self.salesReplies.merging([
            MSSQLObjectQueries.moduleDefinition(schema: "sales", name: "archive"): [
                ["CREATE PROCEDURE archive @before date AS SELECT 1", "0", "P "],
            ],
        ]) { _, new in new }
        let catalog = Self.catalog(RecordedCatalogReads(replies))
        let objects = try await catalog.exportObjects(database: "shop", schema: "sales")

        #expect(try await catalog.fetchObjectDDL(objects[2])
            == "CREATE PROCEDURE [sales].[archive] @before date AS SELECT 1")
    }

    // MARK: - Write dialect

    private static let dialect = MSSQLMobileWriteDialect(databaseTypeId: DatabaseType.mssql.rawValue, currentSchema: "dbo")

    @Test("Rows bind as ? into the bracketed, schema-qualified table, within SQL Server's ceilings")
    func importStatements() async throws {
        let columns = [ColumnInfo(name: "a", typeName: "int", ordinalPosition: 0)]
        let statements = try await Self.dialect.importStatements(table: "t", schema: "sales", columns: columns)

        #expect(statements.insertStatement(columns: ["a"], values: [.text("1")])?.sql
            == "INSERT INTO [sales].[t] ([a]) VALUES (?)")
        #expect(statements.maxBindParameters == 2_100)
        #expect(statements.maxRowsPerInsert == 1_000)
    }

    @Test("With the import's database the rows go to a three-part name, whatever database the session is on")
    func importStatementsNameTheDatabase() async throws {
        let dialect = MSSQLMobileWriteDialect(
            databaseTypeId: DatabaseType.mssql.rawValue, currentSchema: "dbo", database: "sales_db"
        )
        let columns = [ColumnInfo(name: "a", typeName: "int", ordinalPosition: 0)]

        let named = try await dialect.importStatements(table: "t", schema: "sales", columns: columns)
        let defaulted = try await dialect.importStatements(table: "t", schema: nil, columns: columns)

        #expect(named.insertStatement(columns: ["a"], values: [.text("1")])?.sql
            == "INSERT INTO [sales_db].[sales].[t] ([a]) VALUES (?)")
        #expect(defaulted.insertStatement(columns: ["a"], values: [.text("1")])?.sql
            == "INSERT INTO [sales_db].[dbo].[t] ([a]) VALUES (?)")
        #expect(dialect.namesDatabase)
        #expect(Self.dialect.namesDatabase == false)
    }

    @Test("A new table goes into the session's schema when the import names an empty one")
    func createTableInCurrentSchema() throws {
        let definition = PluginCreateTableDefinition(
            tableName: "t", columns: [PluginColumnDefinition(name: "a", dataType: "int", isPrimaryKey: true)]
        )
        let statements = try Self.dialect.createTableStatements(definition: definition, schema: "")

        #expect(statements.first?.hasPrefix("CREATE TABLE [dbo].[t] (") == true)
    }

    private static func identityColumn(_ identity: PluginIdentityOptions?) -> PluginColumnDefinition {
        PluginColumnDefinition(
            name: "id", dataType: "bigint", isNullable: false, autoIncrement: true, generationExpression: nil,
            generationKind: nil, ddlSpelling: nil, ddlDefault: nil, ddlGenerationExpression: nil, ddlCollation: nil,
            columnCheck: nil, identity: identity
        )
    }

    @Test("An identity column is written with the seed and increment it was read with, and a new one with (1,1)")
    func identityColumnKeepsItsSeedAndIncrement() {
        let row = MSSQLColumnRow(
            name: "id", dataType: "bigint", characterMaxLength: nil, numericPrecision: nil, numericScale: nil,
            isNullable: false, defaultValue: nil, isIdentity: true, isPrimaryKey: false,
            identitySeed: "1000", identityIncrement: "5"
        )
        let read = Self.identityColumn(row.pluginColumnInfo.identity)

        #expect(MSSQLTableDefinitionSQL.refusal(for: read) == nil)
        #expect(MSSQLTableDefinitionSQL.columnDefinition(read, inlinePrimaryKey: nil) == "[id] bigint IDENTITY(1000,5) NOT NULL")
        #expect(MSSQLTableDefinitionSQL.columnDefinition(Self.identityColumn(nil), inlinePrimaryKey: nil)
            == "[id] bigint IDENTITY(1,1) NOT NULL")
    }

    @Test("A seed that is not a whole number, or that the catalog did not give, refuses the column with its reason")
    func unwritableIdentityIsRefused() {
        let unread = MSSQLColumnRow(
            name: "id", dataType: "bigint", characterMaxLength: nil, numericPrecision: nil, numericScale: nil,
            isNullable: false, defaultValue: nil, isIdentity: true, isPrimaryKey: false
        )
        for identity in [unread.pluginColumnInfo.identity, PluginIdentityOptions(seed: "1); DROP TABLE t; --", increment: "1")] {
            let column = Self.identityColumn(identity)
            let text = "\(identity?.seed ?? ""),\(identity?.increment ?? "")"
            #expect(MSSQLTableDefinitionSQL.refusal(for: column) == MSSQLDefinitionRefusal.identity("id", text).reason)
            #expect(MSSQLTableDefinitionSQL.columnDefinition(column, inlinePrimaryKey: nil) == nil)
        }
    }

    // `definition` as `sys.computed_columns` stores it, read and handed back the way a copy does.
    private static func computed(
        _ definition: String?,
        name: String = "total",
        persisted: Bool = false,
        nullable: Bool = true,
        type: String = "int",
        isPrimaryKey: Bool = false,
        comment: String? = nil
    ) -> PluginColumnDefinition {
        let info = MSSQLColumnRow(
            name: name, dataType: type, characterMaxLength: nil, numericPrecision: nil, numericScale: nil,
            isNullable: nullable, defaultValue: nil, isIdentity: false, isPrimaryKey: false,
            isComputed: true, computedDefinition: definition, isPersisted: persisted
        ).pluginColumnInfo
        return PluginColumnDefinition(
            name: info.name, dataType: info.dataType, isNullable: info.isNullable, isPrimaryKey: isPrimaryKey,
            comment: comment, generationExpression: info.generationExpression, generationKind: info.generationKind
        )
    }

    @Test("A computed column reads with its formula and is written back as one")
    func computedColumnKeepsItsFormula() {
        let plain = Self.computed("([price]*[qty])")
        #expect(plain.generationExpression == "[price]*[qty]")
        #expect(plain.generationKind == .virtual)
        #expect(MSSQLTableDefinitionSQL.refusal(for: plain) == nil)
        #expect(MSSQLTableDefinitionSQL.columnDefinition(plain, inlinePrimaryKey: nil) == "[total] AS ([price]*[qty])")

        let key = Self.computed("([price]*[qty])", persisted: true, nullable: false, isPrimaryKey: true)
        #expect(key.generationKind == .stored)
        #expect(MSSQLTableDefinitionSQL.columnDefinition(key, inlinePrimaryKey: "PRIMARY KEY")
            == "[total] AS ([price]*[qty]) PERSISTED NOT NULL PRIMARY KEY")
    }

    // The server refuses a value written to either, but only one of them has a formula.
    @Test("A rowversion column is generated without being computed")
    func rowversionIsNotComputed() {
        let info = MSSQLColumnRow(
            name: "rv", dataType: "timestamp", characterMaxLength: nil, numericPrecision: nil, numericScale: nil,
            isNullable: false, defaultValue: nil, isIdentity: false, isPrimaryKey: false, isServerGenerated: true
        ).pluginColumnInfo
        #expect(info.isGenerated)
        #expect(info.generationKind == nil)
        #expect(info.generationExpression == nil)
    }

    @Test("A formula the login cannot read refuses the column, never writes it as an ordinary one")
    func unreadFormulaIsRefused() {
        let unread = Self.computed(nil)
        #expect(MSSQLTableDefinitionSQL.refusal(for: unread) == MSSQLDefinitionRefusal.unreadComputedColumn("total").reason)
        #expect(MSSQLTableDefinitionSQL.columnDefinition(unread, inlinePrimaryKey: nil) == nil)
        #expect(MSSQLTableDefinitionSQL.computedChangeRefusal(from: unread, to: Self.computed("([a])"))
            == .unreadComputedColumn("total"))
    }

    private static func modify(_ old: PluginColumnDefinition, _ new: PluginColumnDefinition) -> String? {
        MSSQLTableDefinitionSQL.modifyComputedColumn(from: old, to: new, table: "t", schema: "dbo")
    }

    @Test("A computed column can gain or lose PERSISTED and change its description")
    func computedColumnChanges() {
        let formula = "([price]*[qty])"
        #expect(Self.modify(Self.computed(formula), Self.computed(formula, persisted: true))
            == "ALTER TABLE [dbo].[t] ALTER COLUMN [total] ADD PERSISTED")
        // NOT NULL is declared with PERSISTED and goes with it.
        #expect(Self.modify(Self.computed(formula, persisted: true, nullable: false), Self.computed(formula))
            == "ALTER TABLE [dbo].[t] ALTER COLUMN [total] DROP PERSISTED")
        let described = Self.modify(Self.computed(formula), Self.computed(formula, comment: "Net"))
        #expect(described?.contains("sp_updateextendedproperty") == true)
        #expect(described?.contains("ALTER COLUMN") == false)
        #expect(Self.modify(Self.computed(formula), Self.computed(formula)) == nil)
    }

    @Test("What SQL Server cannot change on a computed column is refused and writes nothing")
    func refusedComputedColumnChanges() {
        let total = Self.computed("([price]*[qty])")
        let ordinary = PluginColumnDefinition(name: "total", dataType: "int")
        let changes = [
            (ordinary, total),
            (total, ordinary),
            (total, Self.computed("([price])")),
            (total, Self.computed("([price]*[qty])", name: "sum")),
            (total, Self.computed("([price]*[qty])", type: "bigint")),
            (total, Self.computed("([price]*[qty])", persisted: true, nullable: false)),
        ]
        for (old, new) in changes {
            #expect(MSSQLTableDefinitionSQL.computedChangeRefusal(from: old, to: new) != nil)
            #expect(Self.modify(old, new) == nil)
        }
        #expect(MSSQLTableDefinitionSQL.computedChangeRefusal(
            from: ordinary, to: PluginColumnDefinition(name: "sum", dataType: "bigint")
        ) == nil)
    }

    @Test("A column type the writer cannot spell refuses the table with its reason")
    func createTableRefusalNamesTheColumn() throws {
        let column = PluginColumnDefinition(name: "a", dataType: "int; DROP TABLE x")
        let definition = PluginCreateTableDefinition(tableName: "t", columns: [column])
        let reason = try #require(MSSQLTableDefinitionSQL.refusal(for: column))

        #expect(throws: MobileTransferRefusal(reason: reason)) {
            _ = try Self.dialect.createTableStatements(definition: definition, schema: "dbo")
        }
    }
}
