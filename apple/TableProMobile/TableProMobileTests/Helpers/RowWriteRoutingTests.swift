import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

@MainActor
struct RowWriteRoutingTests {
    private let columns = [
        ColumnInfo(name: "id", typeName: "UInt64", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
        ColumnInfo(name: "name", typeName: "String", ordinalPosition: 1)
    ]

    private func loadedBrowser(_ plugin: StubPluginDriver, rowLocators: [String?]? = nil) async -> DataBrowserViewModel {
        plugin.scriptedColumns = [
            PluginColumnInfo(name: "id", dataType: "UInt64", isNullable: false, isPrimaryKey: true),
            PluginColumnInfo(name: "name", dataType: "String")
        ]
        plugin.scriptedResult = PluginQueryResult(
            columns: ["id", "name"], columnTypeNames: ["UInt64", "String"], rows: [["1", nil]],
            rowsAffected: 0, timing: PluginQueryTiming(total: 0)
        )
        plugin.scriptedResult.rowLocators = rowLocators
        let vm = DataBrowserViewModel()
        vm.attach(session: session(plugin), table: TableInfo(name: "events"), databaseType: .clickhouse, host: "localhost")
        await vm.load(isInitial: true)
        return vm
    }

    private func session(_ plugin: StubPluginDriver, identity: RowIdentity = .everyColumn) -> ConnectionSession {
        let driver = PluginRowWritingDriver(plugin: plugin, dialedHosts: [], rowIdentity: identity, readsOnly: { _ in true })
        return ConnectionSession(connectionId: UUID(), driver: driver, activeDatabase: "default")
    }

    @Test("Every-column identity locates a row only when every cell holds its full value")
    func everyColumnNeedsExactCells() {
        let exact = RowLocator.locate(
            cells: [.text("1"), .null], columns: columns, columnDetails: columns, identity: .everyColumn, databaseType: .clickhouse
        )
        let cut = RowLocator.locate(
            cells: [.text("1"), .truncatedText(prefix: "a", totalBytes: 9_000, ref: nil)],
            columns: columns, columnDetails: columns, identity: .everyColumn, databaseType: .clickhouse
        )
        let binary = RowLocator.locate(
            cells: [.text("1"), .binary(byteCount: 4, ref: nil)],
            columns: columns, columnDetails: columns, identity: .everyColumn, databaseType: .clickhouse
        )

        #expect(exact?.row == ["1", nil])
        #expect(exact?.keyValues == nil)
        #expect(cut == nil)
        #expect(binary == nil)
    }

    // With asterisk_include_materialized_columns a read holds MATERIALIZED values, which a save of their source changes.
    @Test("Every-column identity leaves out generated columns, whose values follow their sources")
    func everyColumnSkipsGeneratedColumns() {
        let total = ColumnInfo(name: "total", typeName: "UInt64", ordinalPosition: 2, isGenerated: true)
        let read = columns + [total]
        let located = RowLocator.locate(
            cells: [.text("1"), .text("signup"), .truncatedText(prefix: "9", totalBytes: 9_000, ref: nil)],
            columns: read, columnDetails: read, identity: .everyColumn, databaseType: .clickhouse
        )

        #expect(located?.row == ["1", "signup"])
        #expect(located?.columnNames(of: read) == ["id", "name"])
        #expect(!RowLocator.canLocate(
            identity: .everyColumn, columns: [total], columnDetails: read, databaseType: .clickhouse
        ))
    }

    @Test("Key-column identity still needs a plain-text key, as before")
    func keyColumnsNeedTextKeys() {
        let located = RowLocator.locate(
            cells: [.text("1"), .truncatedText(prefix: "a", totalBytes: 9_000, ref: nil)],
            columns: columns, columnDetails: columns, identity: .keyColumns, databaseType: .mssql
        )

        #expect(located?.keyValues?.map { $0.value } == ["1"])
    }

    @Test("A SQL Server sql_variant key does not locate a row, since its text does not say which value it holds")
    func variantKeyDoesNotLocate() {
        let variantKey = [
            ColumnInfo(name: "id", typeName: "sql_variant", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
            ColumnInfo(name: "name", typeName: "nvarchar", ordinalPosition: 1)
        ]
        func located(_ type: DatabaseType) -> RowLocator? {
            RowLocator.locate(
                cells: [.text("1"), .text("a")], columns: variantKey, columnDetails: variantKey, identity: .keyColumns,
                databaseType: type
            )
        }

        #expect(located(.mssql) == nil)
        #expect(!RowLocator.canLocate(identity: .keyColumns, columns: variantKey, columnDetails: variantKey, databaseType: .mssql))
        #expect(located(.sqlite)?.keyValues?.map { $0.value } == ["1"])
    }

    @Test("A row edit on an engine that writes its own rows goes to its writer with the row as read")
    func rowDetailSavesThroughTheWriter() async throws {
        let plugin = StubPluginDriver()
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)

        let saved = await vm.saveChanges()

        #expect(saved)
        let change = try #require(plugin.generatedChanges.first)
        #expect(change.type == .update)
        #expect(change.originalRow == ["1", "signup"])
        #expect(plugin.parameterizedQueries.map { $0.query } == ["WRITE update events"])
        #expect(plugin.parameterizedQueries.first?.parameters == ["1", "signup", "all_1_1_0"])
        #expect(plugin.plainQueries.isEmpty)
    }

    @Test("A row holding a cut-off value cannot be edited where rows are matched on every column")
    func cutOffRowIsReadOnly() {
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .truncatedText(prefix: "a", totalBytes: 9_000, ref: nil)])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(StubPluginDriver()),
            columnDetails: columns
        )

        #expect(vm.canEdit == false)
    }

    @Test("A delete on an engine that writes its own rows sends the whole row to its writer")
    func browserDeletesThroughTheWriter() async throws {
        let plugin = StubPluginDriver()
        let vm = await loadedBrowser(plugin)

        let deleted = await vm.deleteRow(RowLocator(row: ["1", "signup"], keyValues: nil))

        #expect(deleted)
        let change = try #require(plugin.generatedChanges.first)
        #expect(change.type == .delete)
        #expect(change.originalRow == ["1", "signup"])
    }

    @Test("A delete reaches the writer with the locator its page was read with")
    func browserDeleteCarriesTheRowLocator() async throws {
        let plugin = StubPluginDriver()
        let vm = await loadedBrowser(plugin, rowLocators: ["L0"])

        let locator = try #require(vm.rowLocator(forRowAt: 0))
        let deleted = await vm.deleteRow(locator)

        #expect(deleted)
        #expect(plugin.generatedChanges.map { $0.type } == [.delete])
        #expect(plugin.writeContexts.map { $0.rowLocators } == [[0: "L0"]])
    }

    @Test("A row-detail save reaches the writer with the row's locator, and a second save on the same screen does too")
    func rowDetailSavesCarryTheRowLocator() async throws {
        let plugin = StubPluginDriver()
        let browser = await loadedBrowser(plugin, rowLocators: ["L0"])
        plugin.rowCounts = [1, 1, 1, 1]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: browser.window.rows,
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )

        vm.startEditing()
        vm.setEditedValue("signup", at: 1)
        let first = await vm.saveChanges()
        let firstContexts = plugin.writeContexts
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)
        let second = await vm.saveChanges()
        let secondContexts = plugin.writeContexts.dropFirst(firstContexts.count)

        #expect(first)
        #expect(second)
        #expect(!firstContexts.isEmpty)
        #expect(!secondContexts.isEmpty)
        #expect(plugin.writeContexts.allSatisfy { $0.rowLocators == [0: "L0"] })
    }

    @Test("A row matched on every value is looked up with the writer's own predicates before it changes")
    func identityIsLookedUpFirst() async throws {
        let plugin = StubPluginDriver()
        let vm = await loadedBrowser(plugin)

        _ = await vm.deleteRow(RowLocator(row: ["1", nil], keyValues: nil))

        let first = try #require(plugin.rowLookups.first)
        #expect(first.query == #"SELECT 1 FROM "events" WHERE "id" = ? AND "name" IS NULL LIMIT 2"#)
        #expect(first.parameters == ["1"])
    }

    @Test("A change runs on the rows its writer's lookup found, bound after its own values, then is checked")
    func changeIsPinnedToTheRowItFound() async throws {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1]
        let driver = PluginRowWritingDriver(plugin: plugin, dialedHosts: [], rowIdentity: .everyColumn, readsOnly: { _ in true })
        let writes = try driver.updateWrites(
            table: "events", schema: nil, columns: ["id", "name"], originalRow: ["1", "signup"], documentLocator: nil,
            changes: [(column: "name", value: "purchase")]
        )

        _ = try await driver.run(writes)

        let write = try #require(plugin.parameterizedQueries.first)
        #expect(write.query == "WRITE update events")
        #expect(write.parameters == ["1", "signup", "all_1_1_0"])
        #expect(plugin.rowLookups.map { $0.query } == ["LOOKUP update events"])
        #expect(plugin.checks.map { $0.parameters } == [["1", "signup", "purchase"]])
    }

    @Test("A save whose row gained an identical twin after the first check is refused and writes nothing")
    func identicalTwinBeforeTheWriteIsRefused() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 2]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)

        let saved = await vm.saveChanges()

        #expect(!saved)
        #expect(vm.operationError?.title == String(localized: "Identical Rows"))
        #expect(plugin.parameterizedQueries.isEmpty)
    }

    // A merge between the lookup and the write moves the row to a new part, so the pinned write changes nothing.
    @Test("A save the server did not apply says the row is gone and keeps the typed value")
    func unappliedSaveSaysTheRowIsGone() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 1]
        plugin.checkRows = [1]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)

        let saved = await vm.saveChanges()

        #expect(!saved)
        #expect(vm.operationError?.title == String(localized: "Row Not Found"))
        #expect(vm.isEditing)
        #expect(plugin.parameterizedQueries.count == 1)
    }

    @Test("A save whose check finds no row left as it was counts as saved")
    func sameValueSaveCountsAsSaved() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 1]
        plugin.checkRows = [0]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )
        vm.startEditing()
        vm.setEditedValue("signup ", at: 1)

        let saved = await vm.saveChanges()

        #expect(saved)
        #expect(plugin.checks.last?.parameters == ["1", "signup", "signup "])
    }

    @Test("A delete whose row another client removed first sends no write and counts as done")
    func deleteOfARemovedRowSucceeds() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 0]
        let vm = await loadedBrowser(plugin)

        let deleted = await vm.deleteRow(RowLocator(row: ["1", "signup"], keyValues: nil))

        #expect(deleted)
        #expect(vm.operationError == nil)
        #expect(plugin.parameterizedQueries.isEmpty)
    }

    @Test("An edit is refused when another row holds the same value in every column")
    func identicalRowEditIsRefused() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [2]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)

        let saved = await vm.saveChanges()

        #expect(!saved)
        #expect(vm.operationError?.title == String(localized: "Identical Rows"))
        #expect(plugin.parameterizedQueries.isEmpty)
    }

    @Test("A save confirmed after its row changed elsewhere says the row is gone and writes nothing")
    func confirmedSaveRechecksTheRow() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 0]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns,
            safeModeLevel: { .confirmWrites }
        )
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)

        let ranAtOnce = await vm.saveChanges()
        let confirmed = await vm.executePendingSave()

        #expect(!ranAtOnce)
        #expect(!confirmed)
        #expect(vm.operationError?.title == String(localized: "Row Not Found"))
        #expect(vm.isEditing)
        #expect(plugin.parameterizedQueries.isEmpty)
    }

    @Test("A delete is refused when another row holds the same value in every column")
    func identicalRowDeleteIsRefused() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [2]
        let vm = await loadedBrowser(plugin)

        let deleted = await vm.deleteRow(RowLocator(row: ["1", "signup"], keyValues: nil))

        #expect(!deleted)
        #expect(vm.operationError?.title == String(localized: "Identical Rows"))
        #expect(plugin.generatedChanges.isEmpty)
    }

    @Test("An edit of a row another client changed or deleted says the row is gone and keeps the typed value")
    func editOfAGoneRowFails() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [0]
        let vm = RowDetailViewModel(
            columns: columns,
            rows: [Row(cells: [.text("1"), .text("signup")])],
            initialIndex: 0,
            table: TableInfo(name: "events"),
            session: session(plugin),
            columnDetails: columns
        )
        vm.startEditing()
        vm.setEditedValue("purchase", at: 1)

        let saved = await vm.saveChanges()

        #expect(!saved)
        #expect(vm.operationError?.title == String(localized: "Row Not Found"))
        #expect(vm.isEditing)
        #expect(plugin.parameterizedQueries.isEmpty)
    }

    @Test("A delete whose check still finds its row says so")
    func deleteCheckedStillThereFails() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 1]
        plugin.checkRows = [1]
        let vm = await loadedBrowser(plugin)

        let deleted = await vm.deleteRow(RowLocator(row: ["1", "signup"], keyValues: nil))

        #expect(!deleted)
        #expect(vm.operationError?.title == String(localized: "Row Not Deleted"))
    }

    @Test("A delete whose row is still there afterwards says so")
    func deleteThatLeftItsRowFails() async {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [1, 1, 1]
        let vm = await loadedBrowser(plugin)

        let deleted = await vm.deleteRow(RowLocator(row: ["1", "signup"], keyValues: nil))

        #expect(!deleted)
        #expect(vm.operationError?.title == String(localized: "Row Not Deleted"))
    }

    @Test("An insert on an engine that writes its own rows goes to its writer, leaving out what the row leaves out")
    func insertGoesToTheWriter() throws {
        let plugin = StubPluginDriver()
        let driver = PluginRowWritingDriver(plugin: plugin, dialedHosts: [], rowIdentity: .everyColumn, readsOnly: { _ in true })

        let batch = try #require(try RowInsertPlanner.batch(
            table: "events",
            schema: nil,
            type: .clickhouse,
            driver: driver,
            columns: columns,
            rows: [PayloadRow(values: ["name": .text("x")])]
        ))

        guard case .driver(let writes, _) = batch else {
            Issue.record("expected the driver's own writes")
            return
        }
        #expect(writes.map(\.statement) == ["WRITE insert events"])
        #expect(plugin.generatedInserts[0] == [.text(PluginRowWritingDriver.defaultSentinel), "x"])
    }

    @Test("A SQL Server row save names the database the row was read in, in front of its schema")
    func sqlServerSaveNamesTheDatabase() async {
        let driver = MockDatabaseDriver()
        driver.scriptedExecuteResults = [.success(QueryResult(columns: [], rows: [], rowsAffected: 1, executionTime: 0))]
        let details = [
            ColumnInfo(name: "id", typeName: "int", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
            ColumnInfo(name: "note", typeName: "nvarchar", ordinalPosition: 1)
        ]
        let vm = RowDetailViewModel(
            columns: details,
            rows: [Row(cells: [.text("1"), .text("old")])],
            initialIndex: 0,
            table: TableInfo(name: "orders"),
            session: ConnectionSession(connectionId: UUID(), driver: driver, activeDatabase: "staging"),
            columnDetails: details,
            databaseType: .mssql,
            schema: "dbo",
            database: "shop"
        )
        vm.startEditing()
        vm.setEditedValue("new", at: 1)

        let saved = await vm.saveChanges()

        #expect(saved)
        #expect(driver.executedQueries == ["UPDATE [shop].[dbo].[orders] SET [note] = N'new' WHERE [id] = 1"])
    }

    @Test("A SQL Server delete batch names the database in front of the schema")
    func sqlServerDeleteBatchNamesTheDatabase() throws {
        let details = [ColumnInfo(name: "id", typeName: "int", isPrimaryKey: true, isNullable: false, ordinalPosition: 0)]
        let batch = try RowWriteBatch.delete(
            table: "orders", schema: "dbo", database: "shop", type: .mssql, driver: MockDatabaseDriver(),
            columns: ["id"], columnDetails: details, locator: RowLocator(row: ["1"], keyValues: [(column: "id", value: "1")])
        )

        #expect(batch?.statements == ["DELETE FROM [shop].[dbo].[orders] WHERE [id] = 1"])
    }

    // D1's plugin generates no row writes; behind a row writer every edit failed with "cannot write this change".
    @Test("A D1 edit, delete and insert become SQLite statements keyed on the primary key")
    func cloudflareD1WritesAreSQL() throws {
        let driver = CloudflareD1BackedDriver(d1: CloudflareD1PluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "token", database: "app"
        )))
        let details = [
            ColumnInfo(name: "id", typeName: "INTEGER", isPrimaryKey: true, isNullable: false, ordinalPosition: 0),
            ColumnInfo(name: "name", typeName: "TEXT", ordinalPosition: 1)
        ]
        let locator = RowLocator(row: ["1", "signup"], keyValues: [(column: "id", value: "1")])

        let update = try RowWriteBatch.update(
            table: "events", schema: nil, type: .cloudflareD1, driver: driver, columns: ["id", "name"],
            columnDetails: details, locator: locator, changes: [(column: "name", value: "it's")]
        )
        let delete = try RowWriteBatch.delete(
            table: "events", schema: nil, type: .cloudflareD1, driver: driver, columns: ["id", "name"],
            columnDetails: details, locator: locator
        )
        let insert = try RowInsertPlanner.batch(
            table: "events", schema: nil, type: .cloudflareD1, driver: driver, columns: details,
            rows: [PayloadRow(values: ["name": .text("x")])]
        )

        for batch in [update, delete, insert] {
            guard case .sql = batch else {
                Issue.record("a D1 write should be SQL, not the driver's own writes")
                return
            }
        }
        #expect(update?.statements == [#"UPDATE "events" SET "name" = 'it''s' WHERE "id" = 1"#])
        #expect(delete?.statements == [#"DELETE FROM "events" WHERE "id" = 1"#])
        #expect(insert?.statements == [#"INSERT INTO "events" ("name") VALUES ('x')"#])
    }

    @Test("Deleting two identical every-column rows together sends them as one group and checks up to three rows")
    func deletingTwoIdenticalEveryColumnRowsGroupsThem() async throws {
        let plugin = StubPluginDriver()
        plugin.rowCounts = [2, 1, 1, 0]
        let vm = await loadedBrowser(plugin)
        let locator = RowLocator(row: ["1", "signup"], keyValues: nil)

        let deleted = await vm.deleteRows([locator, locator])

        #expect(deleted == 2)
        #expect(plugin.generatedChanges.count == 2)
        #expect(plugin.generatedChanges.allSatisfy { $0.type == .delete })
        #expect(plugin.rowLookups.first?.query == #"SELECT 1 FROM "events" WHERE "id" = ? AND "name" = ? LIMIT 3"#)
        #expect(plugin.writeContexts.first?.columnTypeNames == ["id": "UInt64", "name": "String"])
    }
}
