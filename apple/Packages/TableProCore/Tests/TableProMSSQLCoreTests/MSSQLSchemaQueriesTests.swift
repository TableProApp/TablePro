import Foundation
@testable import TableProMSSQLCore
import Testing

struct MSSQLSchemaQueriesTests {
    @Test func testEscapeHandlesSingleQuote() {
        #expect(MSSQLSchemaQueries.escape("O'Brien") == "O''Brien")
        #expect(MSSQLSchemaQueries.escape("plain") == "plain")
    }

    @Test func testEscapeBracketHandlesClosingBracket() {
        #expect(MSSQLSchemaQueries.escapeBracket("weird]name") == "weird]]name")
    }

    /// A name `sp_rename` accepted verbatim must not close its brackets early and start a new batch.
    @Test func testEscapeBracketDoublesABracketBeforeACombiningMark() {
        #expect(MSSQLSchemaQueries.escapeBracket("v]\u{0301}\nGO") == "v]]\u{0301}\nGO")
        #expect(MSSQLSchemaQueries.bracketed(schema: "dbo", table: "v]\u{0301}") == "[dbo].[v]]\u{0301}]")
    }

    @Test func testBracketedComposesIdentifier() {
        #expect(MSSQLSchemaQueries.bracketed(schema: "dbo", table: "Users") == "[dbo].[Users]")
        #expect(MSSQLSchemaQueries.bracketed(schema: "weird]", table: "x") == "[weird]]].[x]")
    }

    @Test func testDbuseNameIsOneBracketedIdentifierWhateverTheName() {
        #expect(MSSQLSchemaQueries.dbuseName("shop") == "[shop]")
        #expect(MSSQLSchemaQueries.dbuseName("odd];name") == "[odd]];name]")
        #expect(MSSQLSchemaQueries.dbuseName("[shop]") == "[[shop]]]")
        #expect(MSSQLSchemaQueries.dbuseName("[shop];DELETE FROM orders;--]") == "[[shop]];DELETE FROM orders;--]]]")
        #expect(MSSQLSchemaQueries.dbuseName("[shop] DELETE FROM orders --]") == "[[shop]] DELETE FROM orders --]]]")
    }

    /// Unqualified, both views describe the database the connection is using, so every name got that database's
    /// numbers. Measured on SQL Server 2022 connected to AppDb: msdb reported 16 MB and 2 tables instead of 145.
    @Test func testDatabaseMetadataReadsTheNamedDatabasesCatalog() {
        let sql = MSSQLSchemaQueries.databaseMetadata(database: "msdb")

        #expect(sql.contains("FROM [msdb].sys.database_files"))
        #expect(sql.contains("FROM [msdb].sys.tables"))
        #expect(!sql.contains(" sys.database_files"))
        #expect(!sql.contains(" sys.tables"))
    }

    @Test func testDatabaseMetadataEscapesAClosingBracketInTheName() {
        let sql = MSSQLSchemaQueries.databaseMetadata(database: "we]ird")

        #expect(sql.contains("FROM [we]]ird].sys.database_files"))
        #expect(sql.contains("FROM [we]]ird].sys.tables"))
    }

    /// The session runs with ANSI_WARNINGS off, so an int sum over a 2 GB database overflowed to NULL.
    @Test func testSizesAreSummedAsBigintBytes() {
        #expect(MSSQLSchemaQueries.databaseMetadata(database: "AppDb").contains("SUM(CAST(size AS bigint)) * 8192"))
        #expect(MSSQLSchemaQueries.allDatabaseSizes.contains("SUM(CAST(mf.size AS bigint)) * 8192"))
        #expect(MSSQLSchemaQueries.allDatabaseSizes.contains("LEFT JOIN sys.master_files"))
    }

    @Test func testTablesQueryEscapesSchema() {
        let sql = MSSQLSchemaQueries.tables(schema: "O'Brien")
        #expect(sql.contains("N'O''Brien'"))
        #expect(sql.contains("INFORMATION_SCHEMA.TABLES"))
        #expect(sql.contains("'BASE TABLE'"))
        #expect(sql.contains("'VIEW'"))
    }

    @Test func testOneSchemaListingIsFilteredByTheSchemaAlone() {
        let sql = MSSQLSchemaQueries.tables(in: .schema("sales"))
        #expect(sql == MSSQLSchemaQueries.tables(schema: "sales"))
        #expect(sql.contains("WHERE t.TABLE_SCHEMA = N'sales'"))
        #expect(sql.hasPrefix("SELECT t.TABLE_NAME, t.TABLE_TYPE, t.TABLE_SCHEMA, CAST(ep.value AS NVARCHAR(MAX)) AS TABLE_COMMENT\n"))
        #expect(sql.hasSuffix("ORDER BY t.TABLE_NAME"))
        #expect(!sql.contains("INFORMATION_SCHEMA.SCHEMATA"))
    }

    /// The all-schema listing is filtered by the schema list query itself, so a table is listed exactly when its schema
    /// is one `fetchSchemas()` returns. SQL Server rejects an `ORDER BY` inside that subquery, which is why the list is
    /// split from its ordering.
    @Test func testAllSchemaListingIsFilteredByTheSchemaListQuery() {
        let sql = MSSQLSchemaQueries.tables(in: .allSchemas)
        #expect(sql.contains("WHERE t.TABLE_SCHEMA IN (\n\(MSSQLSchemaQueries.listedSchemaNames)\n)"))
        #expect(!sql.contains("ORDER BY SCHEMA_NAME"))
        #expect(sql.hasPrefix("SELECT t.TABLE_NAME, t.TABLE_TYPE, t.TABLE_SCHEMA, CAST(ep.value AS NVARCHAR(MAX)) AS TABLE_COMMENT\n"))
        #expect(sql.contains("AND t.TABLE_TYPE IN ('BASE TABLE', 'VIEW')"))
        #expect(sql.hasSuffix("ORDER BY t.TABLE_SCHEMA, t.TABLE_NAME"))
    }

    @Test func testSchemaSetListingIsFilteredByTheNamedSchemasAlone() {
        let sql = MSSQLSchemaQueries.tables(in: .schemas(["sales", "dbo"]))
        #expect(sql.contains("WHERE t.TABLE_SCHEMA IN (N'sales', N'dbo')\n"))
        #expect(!sql.contains("INFORMATION_SCHEMA.SCHEMATA"))
        #expect(sql.hasPrefix("SELECT t.TABLE_NAME, t.TABLE_TYPE, t.TABLE_SCHEMA, CAST(ep.value AS NVARCHAR(MAX)) AS TABLE_COMMENT\n"))
        #expect(sql.contains("AND t.TABLE_TYPE IN ('BASE TABLE', 'VIEW')"))
        #expect(sql.hasSuffix("ORDER BY t.TABLE_SCHEMA, t.TABLE_NAME"))
    }

    @Test func testSchemaSetListingQuotesEachName() {
        let sql = MSSQLSchemaQueries.tables(in: .schemas(["O'Brien", "日本"]))
        #expect(sql.contains("t.TABLE_SCHEMA IN (N'O''Brien', N'日本')"))
        #expect(!sql.contains("N'O'Brien'"))
    }

    @Test func testEmptySchemaSetListingMatchesNothing() {
        let sql = MSSQLSchemaQueries.tables(in: .schemas([]))
        #expect(sql.contains("WHERE 1 = 0\n"))
        #expect(!(sql.contains("IN ()")))
    }

    @Test func testSchemaListIsTheListedSchemasInOrder() {
        #expect(MSSQLSchemaQueries.schemas == MSSQLSchemaQueries.listedSchemaNames + "\nORDER BY SCHEMA_NAME")
        #expect(!MSSQLSchemaQueries.listedSchemaNames.contains("ORDER BY"))
    }

    @Test func testParseTableRowReadsTheSchemaColumnWhenPresent() {
        #expect(MSSQLSchemaQueries.parseTableRow(["orders", "BASE TABLE", "sales"]) == MSSQLTableRow(name: "orders", isView: false, schema: "sales"))
        #expect(MSSQLSchemaQueries.parseTableRow(["orders", "BASE TABLE"])?.schema == nil)
    }

    @Test func testEveryListingReadsEachObjectsDescription() {
        let scopes: [MSSQLTableListingScope] = [.schema("sales"), .schemas(["sales"]), .allSchemas]
        for sql in scopes.map(MSSQLSchemaQueries.tables(in:)) {
            #expect(sql.contains("""
                LEFT JOIN sys.schemas s ON s.name = t.TABLE_SCHEMA
                LEFT JOIN sys.objects o ON o.schema_id = s.schema_id AND o.name = t.TABLE_NAME
                LEFT JOIN sys.extended_properties ep
                    ON ep.class = 1 AND ep.major_id = o.object_id AND ep.minor_id = 0 AND ep.name = 'MS_Description'
                """))
        }
    }

    @Test func testParseTableRowReadsTheCommentAndAnEmptyOneIsNone() {
        #expect(
            MSSQLSchemaQueries.parseTableRow(["customers", "BASE TABLE", "sales", "客户表"])
                == MSSQLTableRow(name: "customers", isView: false, schema: "sales", comment: "客户表")
        )
        #expect(MSSQLSchemaQueries.parseTableRow(["v", "VIEW", "sales", ""])?.comment == nil)
        #expect(MSSQLSchemaQueries.parseTableRow(["v", "VIEW", "sales", nil])?.comment == nil)
        #expect(MSSQLSchemaQueries.parseTableRow(["v", "VIEW"])?.comment == nil)
    }

    @Test func testColumnsQueryIncludesIdentityAndPrimaryKey() {
        let sql = MSSQLSchemaQueries.columns(schema: "dbo", table: "Users")
        #expect(sql.contains("IsIdentity"))
        #expect(sql.contains("PRIMARY KEY"))
        #expect(sql.contains("N'Users'"))
        #expect(sql.contains("N'dbo'"))
    }

    @Test func testColumnsQueryQuotesBothNamesBeforeResolvingTheObject() {
        let sql = MSSQLSchemaQueries.columns(schema: "x.y", table: "a.b")
        #expect(sql.contains("OBJECT_ID(QUOTENAME(c.TABLE_SCHEMA) + '.' + QUOTENAME(c.TABLE_NAME))"))
        #expect(!(sql.contains("OBJECT_ID(c.TABLE_SCHEMA + '.' + c.TABLE_NAME)")))
    }

    @Test func testColumnsQueryReportsRowversionAndPeriodColumnsAsServerGenerated() {
        let sql = MSSQLSchemaQueries.columns(schema: "dbo", table: "Users")
        #expect(sql.contains("WHEN c.DATA_TYPE = 'timestamp' THEN 1"))
        #expect(sql.contains("'GeneratedAlwaysType') > 0 THEN 1"))
        #expect(sql.contains("AS IS_SERVER_GENERATED"))
    }

    // INFORMATION_SCHEMA.COLUMNS.COLUMN_DEFAULT stops at 4,000 characters and can leave a literal open.
    @Test func testColumnReadsTakeTheWholeDefaultFromItsConstraint() {
        let reads = [
            MSSQLSchemaQueries.columns(schema: "dbo", table: "notes"),
            MSSQLSchemaQueries.allColumns(schema: "dbo"),
            MSSQLSchemaQueries.temporaryColumns(table: "#notes"),
        ]
        for sql in reads {
            #expect(!sql.contains("c.COLUMN_DEFAULT"))
            #expect(sql.contains("dc.definition AS COLUMN_DEFAULT"))
            #expect(sql.contains("default_constraints dc ON dc.object_id = sc.default_object_id"))
        }
    }

    @Test func testAllColumnsQueryCarriesTheTableNameAfterTheParsedColumns() {
        let sql = MSSQLSchemaQueries.allColumns(schema: "dbo")
        #expect(sql.contains("AS HAS_DEFAULT,\n    c.TABLE_NAME"))
        #expect(sql.contains("c.TABLE_SCHEMA = N'dbo'"))
        #expect(MSSQLSchemaQueries.allColumnsTableNameIndex == 18)
    }

    // Without COLLATION_NAME the Structure editor never knew a column's collation, and ALTER COLUMN reset it.
    @Test func testColumnReadsSelectWhatACreateTableRestates() {
        let reads = [
            MSSQLSchemaQueries.columns(schema: "dbo", table: "orders"),
            MSSQLSchemaQueries.allColumns(schema: "dbo"),
            MSSQLSchemaQueries.temporaryColumns(table: "#orders"),
        ]
        for sql in reads {
            #expect(sql.contains("AS IS_SERVER_GENERATED,\n"))
            #expect(sql.contains("c.COLLATION_NAME,"))
            #expect(sql.contains("cc.definition AS COMPUTED_DEFINITION,"))
            #expect(sql.contains("cc.is_persisted AS IS_PERSISTED,"))
            #expect(sql.contains("CONVERT(varchar(40), idc.seed_value) AS IDENTITY_SEED,"))
            #expect(sql.contains("CONVERT(varchar(40), idc.increment_value) AS IDENTITY_INCREMENT"))
            #expect(sql.contains("computed_columns cc ON cc.object_id = sc.object_id AND cc.column_id = sc.column_id"))
            #expect(sql.contains("identity_columns idc ON idc.object_id = sc.object_id AND idc.column_id = sc.column_id"))
        }
        let temporary = MSSQLSchemaQueries.temporaryColumns(table: "#orders")
        #expect(temporary.contains("LEFT JOIN tempdb.sys.computed_columns cc"))
        #expect(temporary.contains("LEFT JOIN tempdb.sys.identity_columns idc"))
    }

    @Test func testParseColumnRowReadsCollationComputedAndIdentity() throws {
        let identity = try #require(MSSQLSchemaQueries.parseColumnRow(
            ["id", "int", nil, "10", "0", "NO", nil, "1", "1", "0", "0", nil, nil, "0", "1000", "5"]
        ))
        #expect(identity.identitySeed == "1000")
        #expect(identity.identityIncrement == "5")
        #expect(identity.collation == nil)

        let text = try #require(MSSQLSchemaQueries.parseColumnRow(
            ["code", "varchar", "20", nil, nil, "YES", nil, "0", "0", "0", "0", "Latin1_General_CS_AS", nil, nil, nil, nil]
        ))
        #expect(text.collation == "Latin1_General_CS_AS")

        let computed = try #require(MSSQLSchemaQueries.parseColumnRow(
            ["total", "numeric", nil, "21", "2", "YES", nil, "0", "0", "1", "0", nil, "([qty]*[price])", "1", nil, nil]
        ))
        #expect(computed.computedDefinition == "([qty]*[price])")
        #expect(computed.isPersisted)
    }

    @Test func testColumnReadsCarryTheDescriptionOfEachColumn() throws {
        for sql in [MSSQLSchemaQueries.columns(schema: "dbo", table: "t"), MSSQLSchemaQueries.allColumns(schema: "dbo")] {
            #expect(sql.contains("ep.minor_id = sc.column_id AND ep.name = 'MS_Description'"))
        }
        var cells: [String?] = ["code", "varchar", "20"] + Array(repeating: nil, count: 13)
        #expect(try #require(MSSQLSchemaQueries.parseColumnRow(cells + ["the code"])).comment == "the code")
        cells.append("")
        #expect(try #require(MSSQLSchemaQueries.parseColumnRow(cells)).comment == nil)
    }

    @Test func testParseColumnRowOfTheShorterShapeHasNoDefinitionParts() throws {
        let row = try #require(MSSQLSchemaQueries.parseColumnRow(["code", "varchar", "20", nil, nil, "YES", nil, "0", "0"]))
        #expect(row.collation == nil)
        #expect(row.computedDefinition == nil)
        #expect(!row.isPersisted)
        #expect(row.identitySeed == nil)
    }

    @Test func testKeyConstraintsQueryReadsPrimaryAndUniqueKeysInKeyOrder() {
        let sql = MSSQLSchemaQueries.keyConstraints(schema: "sales", table: "o'rders")
        #expect(sql.contains("FROM sys.key_constraints kc"))
        #expect(sql.contains("ON i.object_id = kc.parent_object_id AND i.index_id = kc.unique_index_id"))
        #expect(sql.contains("WHERE kc.parent_object_id = OBJECT_ID(N'[sales].[o''rders]')"))
        #expect(sql.contains("ORDER BY CASE kc.type WHEN 'PK' THEN 0 ELSE 1 END, kc.name, ic.key_ordinal"))
        #expect(!sql.contains("tempdb"))
    }

    @Test func testConstraintReadsOfATemporaryTableUseTempdb() {
        let keys = MSSQLSchemaQueries.keyConstraints(schema: "dbo", table: "#t")
        #expect(keys.contains("FROM tempdb.sys.key_constraints kc"))
        #expect(keys.contains("JOIN tempdb.sys.index_columns ic"))
        #expect(keys.contains("WHERE kc.parent_object_id = OBJECT_ID(N'tempdb..' + QUOTENAME(N'#t'))"))

        let checks = MSSQLSchemaQueries.checkConstraints(schema: "dbo", table: "#t")
        #expect(checks.contains("FROM tempdb.sys.check_constraints cc"))
        #expect(checks.contains("WHERE cc.parent_object_id = OBJECT_ID(N'tempdb..' + QUOTENAME(N'#t'))"))
    }

    @Test func testCheckConstraintsQueryReadsTheStoredDefinition() {
        let sql = MSSQLSchemaQueries.checkConstraints(schema: "dbo", table: "orders")
        #expect(sql.contains("SELECT cc.name, cc.definition, cc.is_disabled, cc.is_not_trusted\n"))
        #expect(sql.contains("FROM sys.check_constraints cc"))
        #expect(sql.contains("WHERE cc.parent_object_id = OBJECT_ID(N'[dbo].[orders]')"))
    }

    // Without the right to the view, reading it fails the whole read.
    @Test func testCheckColumnsAskBeforeReadingTheDependencies() throws {
        let sql = MSSQLSchemaQueries.checkConstraintColumns(schema: "sales", table: "o'rders")
        #expect(sql.hasPrefix("IF HAS_PERMS_BY_NAME(N'sys.sql_expression_dependencies', 'OBJECT', 'SELECT') = 1\n"))
        let branches = sql.components(separatedBy: "\nELSE\n")
        #expect(branches.count == 2)
        let withoutRight = try #require(branches.last)
        #expect(!withoutRight.contains("sql_expression_dependencies"))
        #expect(branches.allSatisfy { $0.contains("COL_NAME(cc.parent_object_id, cc.parent_column_id)") })
        #expect(branches.allSatisfy { $0.contains("WHERE cc.parent_object_id = OBJECT_ID(N'[sales].[o''rders]')") })
    }

    @Test func testACheckWithNoTextIsStillShown() {
        #expect(MSSQLSchemaQueries.checkExpression(definition: "([n]>(1))") == "[n]>(1)")
        #expect(MSSQLSchemaQueries.checkExpression(definition: nil) == MSSQLSchemaQueries.unreadCheck)
    }

    @Test func testDatabaseCollationIsTempdbsForATemporaryTable() {
        #expect(MSSQLSchemaQueries.databaseCollation(forTable: "orders")
            == "SELECT CONVERT(nvarchar(128), DATABASEPROPERTYEX(DB_NAME(), 'Collation'))")
        #expect(MSSQLSchemaQueries.databaseCollation(forTable: "#orders")
            == "SELECT CONVERT(nvarchar(128), DATABASEPROPERTYEX(N'tempdb', 'Collation'))")
    }

    // The CREATE TABLE declares both constraints, so their indexes written again would fail on restore.
    @Test func testIndexDefinitionsLeaveOutConstraintIndexes() {
        let sql = MSSQLSchemaQueries.indexDefinitions(schema: "dbo", table: "orders")
        #expect(sql.contains("AND i.is_primary_key = 0"))
        #expect(sql.contains("AND i.is_unique_constraint = 0"))
        #expect(sql.contains("WHERE i.object_id = OBJECT_ID(N'[dbo].[orders]')"))
        #expect(sql.contains("ORDER BY i.index_id, ic.key_ordinal, ic.index_column_id"))
    }

    // Read as no default, a new row in the grid would write NULL over it.
    @Test func testADefaultThatIsNotShownIsKnown() throws {
        func column(default text: String?, exists: String) throws -> MSSQLColumnRow {
            var row = [String?](repeating: nil, count: MSSQLSchemaQueries.allColumnsTableNameIndex)
            row[0] = "state"
            row[1] = "int"
            row[6] = text
            row[17] = exists
            return try #require(MSSQLSchemaQueries.parseColumnRow(row))
        }
        #expect(try column(default: nil, exists: "1").hasUnreadDefault)
        #expect(try !column(default: nil, exists: "0").hasUnreadDefault)
        #expect(try !column(default: "((4))", exists: "1").hasUnreadDefault)
        #expect(MSSQLSchemaQueries.columns(schema: "dbo", table: "orders")
            .contains("CASE WHEN sc.default_object_id <> 0 THEN 1 ELSE 0 END AS HAS_DEFAULT"))
    }

    // Written without its WHERE, a unique filtered index refuses rows the source holds.
    @Test func testAnIndexWhoseFilterIsNotShownIsListedAndNotWritten() {
        #expect(MSSQLSchemaQueries.indexDefinitions(schema: "dbo", table: "orders")
            .contains("AND NOT (i.has_filter = 1 AND i.filter_definition IS NULL)"))
        #expect(MSSQLSchemaQueries.partsNotShown(schema: "dbo", table: "orders").contains("SELECT N'index', i.name"))

        #expect(!MSSQLSchemaQueries.indexesWithFilters(schema: "dbo", table: "orders").contains("NOT ("))
        #expect(MSSQLSchemaQueries.indexFilter(definition: nil, hasFilter: true) == MSSQLSchemaQueries.unreadIndexFilter)
        #expect(MSSQLSchemaQueries.indexFilter(definition: "([a]>(0))", hasFilter: true) == "([a]>(0))")
        #expect(MSSQLSchemaQueries.indexFilter(definition: nil, hasFilter: false) == nil)
    }

    // Read as a key, `UNIQUE (a) INCLUDE (b)` was written as `UNIQUE (b, a)`, which accepts two rows with the same `a`.
    @Test func testAnIndexListKeepsStoredColumnsOutOfTheKey() {
        let list = MSSQLSchemaQueries.indexList(rows: [
            ["cover", "1", "0", "b", "NONCLUSTERED", nil, "0", "1", "0"],
            ["cover", "1", "0", "a", "NONCLUSTERED", nil, "0", "0", "1"],
            ["cs", "0", "0", "a", "NONCLUSTERED COLUMNSTORE", "([c]>(1))", "1", "0", "0"],
            ["hidden", "0", "0", "a", "NONCLUSTERED", nil, "1", "0", "0"],
        ])
        #expect(list.map(\.name) == ["cover", "cs", "hidden"])
        #expect(list.map(\.keyColumns) == [["a"], ["a"], ["a"]])
        #expect(list.map(\.includedColumns) == [["b"], [], []])
        #expect(list.map(\.descendingColumns) == [["a"], [], []])
        #expect(list.map(\.filter) == [nil, "([c]>(1))", MSSQLSchemaQueries.unreadIndexFilter])
        #expect(list.map(\.isUnique) == [true, false, false])
    }

    @Test func testAnIndexListSaysTheOptionsNoFieldHolds() {
        let list = MSSQLSchemaQueries.indexList(rows: [
            ["plain", "0", "0", "a", "NONCLUSTERED", nil, "0", "0", "0", "0", "0", "0", "0"],
            ["tuned", "1", "0", "a", "NONCLUSTERED", nil, "0", "0", "1", "1", "70", "1", "0"],
            ["tuned", "1", "0", "b", "NONCLUSTERED", nil, "0", "1", "0", "1", "70", "1", "0"],
            ["off", "0", "0", "a", "NONCLUSTERED", nil, "0", "0", "0", "0", "0", "0", "1"],
        ])
        let options = "WITH (PAD_INDEX = ON, FILLFACTOR = 70, IGNORE_DUP_KEY = ON)"
        #expect(list.map(MSSQLSchemaQueries.indexSpelling) == [nil, "([a] DESC) INCLUDE ([b]) \(options)", "([a]) DISABLED"])
        #expect(MSSQLSchemaQueries.indexOptions(inSpelling: "([a] DESC) INCLUDE ([b]) \(options)") == options)
        #expect(MSSQLSchemaQueries.indexOptions(inSpelling: "([a]) DISABLED") == "DISABLED")
    }

    // `sys.index_columns` lists the partition column of an index too, with `key_ordinal` 0 and not as included.
    @Test func testIndexReadsLeaveOutThePartitionColumn() {
        let isKey = "(ic.key_ordinal > 0 OR i.type NOT IN (1, 2))"
        let withIncluded = [
            MSSQLSchemaQueries.indexesWithFilters(schema: "dbo", table: "orders"),
            MSSQLSchemaQueries.indexDefinitions(schema: "dbo", table: "orders"),
        ]
        for sql in withIncluded {
            #expect(sql.contains("AND (\(isKey) OR ic.is_included_column = 1)"))
            #expect(sql.contains("CASE WHEN \(isKey) THEN 0 ELSE 1 END AS is_included"))
        }
        #expect(MSSQLSchemaQueries.indexes(schema: "dbo", table: "orders").contains("AND \(isKey)\n"))
    }

    @Test func testParseKeyConstraintRow() throws {
        let primary = try #require(MSSQLSchemaQueries.parseKeyConstraintRow(["PK_orders", "PK", "CLUSTERED", "id", "0"]))
        #expect(primary == MSSQLKeyConstraintRow(name: "PK_orders", isPrimaryKey: true, indexKind: "CLUSTERED", columnName: "id"))

        let unique = try #require(MSSQLSchemaQueries.parseKeyConstraintRow(["UQ_code", "UQ", "NONCLUSTERED", "code", "1"]))
        #expect(!unique.isPrimaryKey)
        #expect(unique.isDescending)

        #expect(MSSQLSchemaQueries.parseKeyConstraintRow(["PK_orders", "PK", "CLUSTERED", nil, "0"]) == nil)
    }

    @Test func testParseCheckConstraintRow() {
        #expect(MSSQLSchemaQueries.parseCheckConstraintRow(["CK_qty", "([qty]>(0))"])
            == MSSQLCheckConstraintRow(name: "CK_qty", definition: "([qty]>(0))"))
        #expect(MSSQLSchemaQueries.parseCheckConstraintRow(["CK_qty", nil])?.definition == nil)
        #expect(MSSQLSchemaQueries.parseCheckConstraintRow(["CK_qty", "([qty]>(0))", "1", "0"])?.isDisabled == true)
        #expect(MSSQLSchemaQueries.parseCheckConstraintRow(["CK_qty", "([qty]>(0))", "0", "1"])?.isNotTrusted == true)
        #expect(MSSQLSchemaQueries.parseCheckConstraintRow([nil, "(1)"]) == nil)
    }

    @Test func testParseColumnRowReadsServerGeneratedColumns() {
        let rowversion: [String?] = ["RV", "timestamp", nil, nil, nil, "NO", nil, "0", "0", "0", "1"]
        #expect(MSSQLSchemaQueries.parseColumnRow(rowversion)?.isServerGenerated == true)
        #expect(MSSQLSchemaQueries.parseColumnRow(rowversion)?.isGenerated == true)

        let computed: [String?] = ["Doubled", "int", nil, "10", "0", "YES", nil, "0", "0", "1", "0"]
        #expect(MSSQLSchemaQueries.parseColumnRow(computed)?.isGenerated == true)
        #expect(MSSQLSchemaQueries.parseColumnRow(computed)?.isServerGenerated == false)

        let plain: [String?] = ["Name", "nvarchar", "50", nil, nil, "YES", nil, "0", "0", "0", "0"]
        #expect(MSSQLSchemaQueries.parseColumnRow(plain)?.isGenerated == false)
    }

    @Test func testIndexesQueryUsesBracketedIdentifier() {
        let sql = MSSQLSchemaQueries.indexes(schema: "dbo", table: "Users")
        #expect(sql.contains("OBJECT_ID(N'[dbo].[Users]')"))
        #expect(sql.contains("sys.indexes"))
    }

    @Test func testForeignKeysQueryFiltersByTableAndSchema() {
        let sql = MSSQLSchemaQueries.foreignKeys(schema: "dbo", table: "Orders")
        #expect(sql.contains("sys.foreign_keys"))
        #expect(sql.contains("N'Orders'"))
        #expect(sql.contains("N'dbo'"))
    }

    @Test func testForeignKeysQuerySelectsReferencedSchema() {
        let sql = MSSQLSchemaQueries.foreignKeys(schema: "dbo", table: "Orders")
        #expect(sql.contains("sr.name AS ref_schema"))
        #expect(sql.contains("JOIN sys.schemas sr ON tr.schema_id = sr.schema_id"))
    }

    @Test func testForeignKeysQueryReadsReferentialActions() {
        let sql = MSSQLSchemaQueries.foreignKeys(schema: "dbo", table: "Orders")
        #expect(sql.contains("fk.delete_referential_action_desc AS on_delete"))
        #expect(sql.contains("fk.update_referential_action_desc AS on_update"))
    }

    @Test func testSchemaWideForeignKeysQueryHasNoTableFilter() {
        let sql = MSSQLSchemaQueries.foreignKeys(schema: "dbo", table: nil)
        #expect(sql.contains("WHERE s.name = N'dbo'\n"))
        #expect(!sql.contains("tp.name = "))
        #expect(sql.contains("tp.name AS table_name"))
    }

    @Test func testParseTableRowDetectsView() {
        let row: [String?] = ["v_active_users", "VIEW"]
        #expect(MSSQLSchemaQueries.parseTableRow(row) == MSSQLTableRow(name: "v_active_users", isView: true))
    }

    @Test func testParseTableRowDefaultsToTable() {
        let row: [String?] = ["users", "BASE TABLE"]
        #expect(MSSQLSchemaQueries.parseTableRow(row) == MSSQLTableRow(name: "users", isView: false))
    }

    @Test func testParseTableRowRejectsMissingName() {
        #expect(MSSQLSchemaQueries.parseTableRow([nil, "BASE TABLE"]) == nil)
    }

    @Test func testParseColumnRowExtractsAllFields() {
        let row: [String?] = ["id", "int", nil, "10", "0", "NO", nil, "1", "1"]
        let parsed = MSSQLSchemaQueries.parseColumnRow(row)
        #expect(parsed?.name == "id")
        #expect(parsed?.dataType == "int")
        #expect(parsed?.isNullable == false)
        #expect(parsed?.isIdentity == true)
        #expect(parsed?.isPrimaryKey == true)
    }

    @Test func testColumnDisplayTypeForFixedSizeOmitsLength() {
        let row: [String?] = ["id", "int", "4", nil, nil, "NO", nil, "0", "0"]
        #expect(MSSQLSchemaQueries.parseColumnRow(row)?.displayType == "int")
    }

    @Test func testColumnDisplayTypeForVarcharIncludesLength() {
        let row: [String?] = ["name", "nvarchar", "100", nil, nil, "YES", nil, "0", "0"]
        #expect(MSSQLSchemaQueries.parseColumnRow(row)?.displayType == "nvarchar(100)")
    }

    @Test func testColumnDisplayTypeForMaxLengthRendersMax() {
        let row: [String?] = ["body", "varchar", "-1", nil, nil, "YES", nil, "0", "0"]
        #expect(MSSQLSchemaQueries.parseColumnRow(row)?.displayType == "varchar(max)")
    }

    @Test func testColumnDisplayTypeForDecimalIncludesPrecisionScale() {
        let row: [String?] = ["amount", "decimal", nil, "18", "2", "NO", nil, "0", "0"]
        #expect(MSSQLSchemaQueries.parseColumnRow(row)?.displayType == "decimal(18,2)")
    }

    @Test func testParseIndexRowExtractsFlags() {
        let row: [String?] = ["IX_users_email", "1", "0", "email"]
        let parsed = MSSQLSchemaQueries.parseIndexRow(row)
        #expect(parsed?.name == "IX_users_email")
        #expect(parsed?.isUnique == true)
        #expect(parsed?.isPrimary == false)
        #expect(parsed?.columnName == "email")
    }

    @Test func testParseIndexRowRejectsMissingColumn() {
        #expect(MSSQLSchemaQueries.parseIndexRow(["IX_x", "0", "0", nil]) == nil)
    }

    @Test func testParseForeignKeyRowExtractsAll() {
        let row: [String?] = ["FK_orders_users", "user_id", "users", "id", "sales"]
        let parsed = MSSQLSchemaQueries.parseForeignKeyRow(row)
        #expect(parsed?.constraintName == "FK_orders_users")
        #expect(parsed?.columnName == "user_id")
        #expect(parsed?.referencedTable == "users")
        #expect(parsed?.referencedColumn == "id")
        #expect(parsed?.referencedSchema == "sales")
    }

    @Test func testParseForeignKeyRowReadsActionsAndTable() {
        let row: [String?] = ["FK_orders_users", "user_id", "users", "id", "dbo", "SET_NULL", "CASCADE", "orders"]
        let parsed = MSSQLSchemaQueries.parseForeignKeyRow(row)
        #expect(parsed?.onDelete == "SET NULL")
        #expect(parsed?.onUpdate == "CASCADE")
        #expect(parsed?.table == "orders")
    }

    @Test func testParseForeignKeyRowSpellsNoActionWithASpace() {
        let row: [String?] = ["FK_orders_users", "user_id", "users", "id", "dbo", "NO_ACTION", "SET_DEFAULT", "orders"]
        let parsed = MSSQLSchemaQueries.parseForeignKeyRow(row)
        #expect(parsed?.onDelete == "NO ACTION")
        #expect(parsed?.onUpdate == "SET DEFAULT")
    }

    @Test func testParseForeignKeyRowWithoutActionsDefaultsToNoAction() {
        let row: [String?] = ["FK_orders_users", "user_id", "users", "id"]
        let parsed = MSSQLSchemaQueries.parseForeignKeyRow(row)
        #expect(parsed?.onDelete == "NO ACTION")
        #expect(parsed?.table == nil)
    }

    @Test func testParseForeignKeyRowWithoutReferencedSchema() {
        let row: [String?] = ["FK_orders_users", "user_id", "users", "id"]
        #expect(MSSQLSchemaQueries.parseForeignKeyRow(row)?.referencedSchema == nil)
    }

    @Test func testQualifiedNamePrefixesSchema() {
        #expect(MSSQLSchemaQueries.qualifiedName(schema: "sales", table: "routeCache") == "[sales].[routeCache]")
    }

    @Test func testQualifiedNameOmitsSchemaWhenNilOrEmpty() {
        #expect(MSSQLSchemaQueries.qualifiedName(schema: nil, table: "routeCache") == "[routeCache]")
        #expect(MSSQLSchemaQueries.qualifiedName(schema: "", table: "routeCache") == "[routeCache]")
    }

    @Test func testBrowseQualifiesNonDefaultSchema() {
        let sql = MSSQLSchemaQueries.browse(
            schema: "sales", table: "routeCache",
            orderByClause: "ORDER BY (SELECT NULL)", offset: 0, limit: 200
        )
        #expect(sql == "SELECT * FROM [sales].[routeCache] ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 200 ROWS ONLY")
    }

    @Test func testBrowseWithoutSchemaStaysUnqualified() {
        let sql = MSSQLSchemaQueries.browse(
            schema: nil, table: "routeCache",
            orderByClause: "ORDER BY (SELECT NULL)", offset: 10, limit: 50
        )
        #expect(sql == "SELECT * FROM [routeCache] ORDER BY (SELECT NULL) OFFSET 10 ROWS FETCH NEXT 50 ROWS ONLY")
    }

    @Test func testFilteredQualifiesSchemaAndAppendsWhere() {
        let sql = MSSQLSchemaQueries.filtered(
            schema: "sales", table: "routeCache", whereClause: "[id] = 1",
            orderByClause: "ORDER BY (SELECT NULL)", offset: 0, limit: 200
        )
        #expect(sql == "SELECT * FROM [sales].[routeCache] WHERE [id] = 1 ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 200 ROWS ONLY")
    }

    @Test func testFilteredOmitsWhenWhereClauseEmpty() {
        let sql = MSSQLSchemaQueries.filtered(
            schema: "sales", table: "routeCache", whereClause: "",
            orderByClause: "ORDER BY (SELECT NULL)", offset: 0, limit: 200
        )
        #expect(sql == "SELECT * FROM [sales].[routeCache] ORDER BY (SELECT NULL) OFFSET 0 ROWS FETCH NEXT 200 ROWS ONLY")
    }

    @Test func testCatalogPredicatesSurviveANonAsciiName() {
        let columns = MSSQLSchemaQueries.columns(schema: "dbo", table: "顧客テーブル")
        #expect(columns.contains("N'顧客テーブル'"))
        #expect(!columns.contains("= '顧客テーブル'"))

        let indexes = MSSQLSchemaQueries.indexes(schema: "dbo", table: "顧客テーブル")
        #expect(indexes.contains("OBJECT_ID(N'[dbo].[顧客テーブル]')"))

        let foreignKeys = MSSQLSchemaQueries.foreignKeys(schema: "スキーマ", table: "顧客テーブル")
        #expect(foreignKeys.contains("N'顧客テーブル'"))
        #expect(foreignKeys.contains("N'スキーマ'"))
    }

    @Test func testFixedCatalogConstantsStayUnprefixed() {
        let tables = MSSQLSchemaQueries.tables(schema: "dbo")
        #expect(tables.contains("IN ('BASE TABLE', 'VIEW')"))
        #expect(MSSQLSchemaQueries.columns(schema: "dbo", table: "t").contains("= 'PRIMARY KEY'"))
        #expect(MSSQLSchemaQueries.schemas.contains("'information_schema'"))
    }

    @Test("The row estimate reads the heap or clustered partitions of the bracketed object")
    func approximateRowCountQuery() {
        #expect(MSSQLSchemaQueries.approximateRowCount(schema: "sales", table: "O'rders]") == """
            SELECT SUM(p.rows)
            FROM sys.partitions p
            WHERE p.object_id = OBJECT_ID(N'[sales].[O''rders]]]') AND p.index_id IN (0, 1)
            """)
    }

    @Test("A rename brackets each part of the column it names, so a schema called [dbo] is not dbo")
    func renameColumnBracketsEachPart() {
        #expect(
            MSSQLSchemaQueries.renameColumnStatement(schema: "sales", table: "orders", column: "id", to: "order_id")
                == "EXEC sp_rename N'[sales].[orders].[id]', N'order_id', 'COLUMN'"
        )
        #expect(
            MSSQLSchemaQueries.renameColumnStatement(schema: "[dbo]", table: "o'rders", column: "a.b", to: "c")
                == "EXEC sp_rename N'[[dbo]]].[o''rders].[a.b]', N'c', 'COLUMN'"
        )
    }
}
