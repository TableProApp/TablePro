//
//  SQLSchemaProviderUnqualifiedScopeTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
@testable import TableProAutocomplete
import TableProPluginKit
import Testing

struct SQLSchemaProviderUnqualifiedScopeTests {
    private static func postgresDriver() -> MockDatabaseDriver {
        let driver = MockDatabaseDriver(connection: TestFixtures.makeConnection(type: .postgresql))
        driver.currentSchema = "public"
        return driver
    }

    private static func source(_ script: ScriptedFetch<[TableInfo]>) -> SQLSchemaProvider.ColumnMetadataSource {
        SQLSchemaProvider.ColumnMetadataSource(
            fetchColumns: { _, _ in [] },
            fetchAllColumns: { [:] },
            fetchSchemaTables: { _ in try await script.fetch() }
        )
    }

    private static let users = TestFixtures.makeTableInfo(name: "users", schema: "public")
    private static let timesheet = TestFixtures.makeTableInfo(name: "timesheet", schema: "attendance")

    @Test("A table in a schema the tab does not resolve names in is not offered without its schema")
    func expandedSchemaTableIsNotOfferedBare() async {
        let driver = Self.postgresDriver()
        let provider = SQLSchemaProvider.reading(from: driver)
        await provider.resetForDatabase(
            "db", tables: [Self.users, Self.timesheet], driver: driver, connection: driver.connection
        )

        let labels = await provider.tableCompletionItems().map(\.label)

        #expect(labels == ["users"])
    }

    @Test("Completing another schema's tables leaves bare completion and the scope's tables alone")
    func qualifiedCompletionDoesNotWidenTheScope() async {
        let script = ScriptedFetch<[TableInfo]>([.success([Self.timesheet])])
        let driver = Self.postgresDriver()
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))
        await provider.resetForDatabase("db", tables: [Self.users], driver: driver, connection: driver.connection)

        let qualified = await provider.tableCompletionItems(inSchema: "attendance").map(\.label)
        let bare = await provider.tableCompletionItems().map(\.label)
        let scopeTables = await provider.getTables().map(\.name)

        #expect(qualified == ["timesheet"])
        #expect(bare == ["users"])
        #expect(scopeTables == ["users"])
    }

    @Test("A bare FROM prefix never offers a table only another schema holds")
    func bareFromPrefixAfterQualifiedCompletion() async {
        let script = ScriptedFetch<[TableInfo]>([.success([Self.timesheet])])
        let driver = Self.postgresDriver()
        let schemaProvider = SQLSchemaProvider(metadataSource: Self.source(script))
        await schemaProvider.resetForDatabase(
            "db", tables: [Self.users], driver: driver, connection: driver.connection
        )
        await schemaProvider.setNamespaces(schemas: ["public", "attendance"], databases: ["db"])
        let completion = SQLCompletionProvider(schemaProvider: schemaProvider, databaseType: .postgresql)

        let qualifiedText = "SELECT * FROM attendance."
        let qualified = await completion.getCompletions(
            text: qualifiedText, cursorPosition: (qualifiedText as NSString).length
        ).items
        let bareText = "SELECT * FROM times"
        let bare = await completion.getCompletions(
            text: bareText, cursorPosition: (bareText as NSString).length
        ).items

        #expect(qualified.map(\.label).contains("timesheet"))
        #expect(!bare.contains { $0.insertText.localizedCaseInsensitiveContains("timesheet") })
    }

    @Test("On an engine without schemas, the scope's own database and a dot read its loaded tables")
    func ownDatabaseQualifierReadsTheLoadedTables() async {
        let script = ScriptedFetch<[TableInfo]>([.success([TestFixtures.makeTableInfo(name: "old_orders")])])
        let driver = MockDatabaseDriver(connection: TestFixtures.makeConnection(type: .mysql))
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))
        await provider.resetForDatabase(
            "shop", tables: [TestFixtures.makeTableInfo(name: "orders")], driver: driver, connection: driver.connection
        )
        await provider.setNamespaces(schemas: [], databases: ["shop", "archive"])

        let own = await provider.tableCompletionItems(inSchema: "SHOP").map(\.label)
        let fetchesBeforeOther = script.calls
        let other = await provider.tableCompletionItems(inSchema: "archive").map(\.label)

        #expect(own == ["orders"])
        #expect(fetchesBeforeOther == 0)
        #expect(other == ["old_orders"])
    }

    @Test("Another database and a dot complete that database's tables on an engine without schemas")
    func databaseQualifierCompletesItsTables() async {
        let script = ScriptedFetch<[TableInfo]>([.success([TestFixtures.makeTableInfo(name: "old_orders")])])
        let driver = MockDatabaseDriver(connection: TestFixtures.makeConnection(type: .mysql))
        let schemaProvider = SQLSchemaProvider(metadataSource: Self.source(script))
        await schemaProvider.resetForDatabase(
            "shop", tables: [TestFixtures.makeTableInfo(name: "orders")], driver: driver, connection: driver.connection
        )
        await schemaProvider.setNamespaces(schemas: [], databases: ["shop", "archive"])
        let completion = SQLCompletionProvider(schemaProvider: schemaProvider, databaseType: .mysql)

        let text = "SELECT * FROM archive."
        let items = await completion.getCompletions(text: text, cursorPosition: (text as NSString).length).items

        #expect(items.map(\.label) == ["old_orders"])
    }

    @Test("A bare name before a dot resolves only to a table the tab can name without its schema")
    func bareNameResolvesWithinTheUnqualifiedScope() async {
        let driver = Self.postgresDriver()
        let provider = SQLSchemaProvider.reading(from: driver)
        await provider.resetForDatabase(
            "db", tables: [Self.users, Self.timesheet], driver: driver, connection: driver.connection
        )
        let reference = TableReference(tableName: "timesheet", alias: "t", schema: "attendance")

        #expect(await provider.resolveAlias("timesheet", in: []) == nil)
        #expect(await provider.resolveAlias("users", in: []) == "users")
        #expect(await provider.resolveAlias("t", in: [reference]) == "timesheet")
        #expect(await provider.resolveAlias("timesheet", in: [reference]) == nil, "the alias hides the table's own name")
        let hiddenUsers = TableReference(tableName: "users", alias: "u", schema: "archive")
        #expect(await provider.resolveAlias("users", in: [hiddenUsers]) == nil, "nor does the default schema's users answer")
        #expect(await provider.resolveAlias("timesheet", in: [TableReference(tableName: "timesheet", alias: nil)]) == "timesheet")
    }

    @Test("The engine's implicit schema, not the browsed one, is what a bare name reaches")
    func implicitSchemaDecidesTheUnqualifiedScope() async throws {
        let connection = TestFixtures.makeConnection(type: .spanner)
        let implicitSchema = try #require(connection.type.implicitSchemaName)
        let driver = MockDatabaseDriver(connection: connection)
        driver.currentSchema = "sales"
        let provider = SQLSchemaProvider.reading(from: driver)
        await provider.resetForDatabase(
            "db",
            tables: [
                TestFixtures.makeTableInfo(name: "singers", schema: implicitSchema),
                TestFixtures.makeTableInfo(name: "orders", schema: "sales")
            ],
            driver: driver,
            connection: connection
        )

        let labels = await provider.tableCompletionItems().map(\.label)

        #expect(labels == ["singers"])
    }

    @Test("An engine with no current schema offers every table without its schema")
    func engineWithoutCurrentSchemaOffersEveryTable() async {
        let provider = SQLSchemaProvider()
        await provider.resetForDatabase(
            "db",
            tables: [
                TestFixtures.makeTableInfo(name: "orders"),
                TestFixtures.makeTableInfo(name: "events", schema: "audit")
            ],
            driver: MockDatabaseDriver()
        )

        let labels = await provider.tableCompletionItems().map(\.label)

        #expect(Set(labels) == ["orders", "events"])
    }

    @Test("A schema with no tables is fetched once, not on every keystroke")
    func emptySchemaIsFetchedOnce() async {
        let script = ScriptedFetch<[TableInfo]>([.success([])])
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))
        await provider.setNamespaces(schemas: ["archive"], databases: [])

        let first = await provider.tableCompletionItems(inSchema: "archive")
        let second = await provider.tableCompletionItems(inSchema: "archive")

        #expect(first.isEmpty)
        #expect(second.isEmpty)
        #expect(script.calls == 1)
    }

    @Test("An empty answer for a schema the catalog does not list is asked again")
    func emptyAnswerForAnUnlistedSchemaIsAskedAgain() async {
        let script = ScriptedFetch<[TableInfo]>([.success([]), .success([Self.timesheet])])
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))

        let first = await provider.tableCompletionItems(inSchema: "attendance").map(\.label)
        let second = await provider.tableCompletionItems(inSchema: "attendance").map(\.label)

        #expect(first.isEmpty)
        #expect(second == ["timesheet"])
        #expect(script.calls == 2)
    }

    @Test("A schema typed in another case fetches the catalog's spelling, which either case then reads")
    func schemaTypedInAnotherCaseFetchesTheCatalogSpelling() async {
        let table = TestFixtures.makeTableInfo(name: "LC_T001", schema: "LC_S050")
        let asked = SchemaSpellingLog()
        let source = SQLSchemaProvider.ColumnMetadataSource(
            fetchColumns: { _, _ in [] },
            fetchAllColumns: { [:] },
            fetchSchemaTables: { schema in
                await asked.append(schema)
                return schema == "LC_S050" ? [table] : []
            }
        )
        let provider = SQLSchemaProvider(metadataSource: source)
        await provider.setNamespaces(schemas: ["LC_S050"], databases: [])

        let lower = await provider.tableCompletionItems(inSchema: "lc_s050").map(\.label)
        let upper = await provider.tableCompletionItems(inSchema: "LC_S050").map(\.label)

        #expect(lower == ["LC_T001"])
        #expect(upper == ["LC_T001"])
        #expect(await asked.spellings == ["LC_S050"])
    }

    @Test("A quoted schema in another case fetches the name as written, which the catalog does not hold")
    func quotedSchemaKeepsItsSpelling() async {
        let table = TestFixtures.makeTableInfo(name: "EMPLOYEES", schema: "HR")
        let asked = SchemaSpellingLog()
        let source = SQLSchemaProvider.ColumnMetadataSource(
            fetchColumns: { _, _ in [] },
            fetchAllColumns: { [:] },
            fetchSchemaTables: { schema in
                await asked.append(schema)
                return schema == "HR" ? [table] : []
            }
        )
        let provider = SQLSchemaProvider(metadataSource: source)
        await provider.setNamespaces(schemas: ["HR"], databases: [])

        let quoted = await provider.tableCompletionItems(inSchema: "hr", isQuoted: true).map(\.label)
        let bare = await provider.tableCompletionItems(inSchema: "hr", isQuoted: false).map(\.label)

        #expect(quoted.isEmpty)
        #expect(bare == ["EMPLOYEES"])
        #expect(await asked.spellings == ["hr", "HR"])
    }

    @Test("Table items are built once per table list")
    func tableItemsAreBuiltOncePerTableList() async {
        let provider = SQLSchemaProvider()
        await provider.updateTables([TestFixtures.makeTableInfo(name: "orders")])

        let firstIDs = await provider.tableCompletionItems().map(\.id)
        let secondIDs = await provider.tableCompletionItems().map(\.id)
        await provider.updateTables([TestFixtures.makeTableInfo(name: "orders"), TestFixtures.makeTableInfo(name: "users")])
        let rewritten = await provider.tableCompletionItems()
        let rewrittenLabels = rewritten.map(\.label)

        #expect(secondIDs == firstIDs)
        #expect(rewrittenLabels == ["orders", "users"])
        #expect(rewritten.first?.id != firstIDs.first)
    }

    @Test("A failed fetch of another schema's tables is asked again")
    func failedSchemaFetchIsRetried() async {
        let script = ScriptedFetch<[TableInfo]>([
            .failure(DatabaseError.queryFailed("timeout")),
            .success([Self.timesheet])
        ])
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))

        let first = await provider.tableCompletionItems(inSchema: "attendance").map(\.label)
        let second = await provider.tableCompletionItems(inSchema: "attendance").map(\.label)

        #expect(first.isEmpty)
        #expect(second == ["timesheet"])
        #expect(script.calls == 2)
    }

    @Test("Concurrent completions of one schema share a single fetch")
    func concurrentSchemaCompletionsShareOneFetch() async {
        let script = ScriptedFetch<[TableInfo]>([.success([Self.timesheet])], holdingCalls: 1)
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))

        let first = Task { await provider.tableCompletionItems(inSchema: "attendance").map(\.label) }
        await script.waitForCalls(1)
        let second = Task { await provider.tableCompletionItems(inSchema: "attendance").map(\.label) }
        for _ in 0..<50 where script.calls < 2 {
            try? await Task.sleep(nanoseconds: 2_000_000)
        }
        script.releaseNextHeldCall()

        #expect(await first.value == ["timesheet"])
        #expect(await second.value == ["timesheet"])
        #expect(script.calls == 1)
    }

    @Test("A fetch a refresh overtook answers its caller and nothing after the refresh")
    func overtakenFetchDoesNotAnswerForTheNewScope() async {
        let roster = TestFixtures.makeTableInfo(name: "roster", schema: "attendance")
        let script = ScriptedFetch<[TableInfo]>([.success([Self.timesheet]), .success([roster])], holdingCalls: 1)
        let driver = Self.postgresDriver()
        let provider = SQLSchemaProvider(metadataSource: Self.source(script))
        await provider.resetForDatabase("db", tables: [Self.users], driver: driver, connection: driver.connection)

        let overtaken = Task { await provider.tableCompletionItems(inSchema: "attendance").map(\.label) }
        await script.waitForCalls(1)
        await provider.resetForDatabase("db", tables: [Self.users], driver: driver, connection: driver.connection)
        script.releaseNextHeldCall()
        let overtakenLabels = await overtaken.value

        let fresh = await provider.tableCompletionItems(inSchema: "attendance").map(\.label)
        let bare = await provider.tableCompletionItems().map(\.label)

        #expect(overtakenLabels == ["timesheet"])
        #expect(fresh == ["roster"])
        #expect(bare == ["users"])
        #expect(script.calls == 2)
    }

    @Test("A field path sample a refresh overtook leaves the cache and the sample after the refresh alone")
    func overtakenFieldPathSampleLeavesTheRefreshedScopeAlone() async {
        let beforeRefresh = PluginFieldPath(path: "customer.name", typeName: "string", depth: 2)
        let afterRefresh = PluginFieldPath(path: "buyer.email", typeName: "string", depth: 2)
        let unexpectedThirdSample = PluginFieldPath(path: "third.sample", typeName: "string", depth: 2)
        let script = ScriptedFetch<[PluginFieldPath]>(
            [.success([beforeRefresh]), .success([afterRefresh]), .success([unexpectedThirdSample])],
            holdingCalls: 2
        )
        let source = SQLSchemaProvider.ColumnMetadataSource(
            fetchColumns: { _, _ in [] },
            fetchAllColumns: { [:] },
            sampleFieldPaths: { _, _ in try await script.fetch() }
        )
        let driver = MockDatabaseDriver()
        let provider = SQLSchemaProvider(metadataSource: source)
        await provider.resetForDatabase("db", tables: [], driver: driver)

        let overtaken = Task { await provider.fieldPaths(for: "orders").map(\.path) }
        await script.waitForCalls(1)
        await provider.resetForDatabase("db", tables: [], driver: driver)
        let current = Task { await provider.fieldPaths(for: "orders").map(\.path) }
        await script.waitForCalls(2)
        script.releaseNextHeldCall()
        let overtakenPaths = await overtaken.value

        let joining = Task { await provider.fieldPaths(for: "orders").map(\.path) }
        for _ in 0..<50 where script.calls < 3 {
            try? await Task.sleep(nanoseconds: 2_000_000)
        }
        script.releaseNextHeldCall()

        #expect(overtakenPaths == ["customer.name"])
        #expect(await current.value == ["buyer.email"])
        #expect(await joining.value == ["buyer.email"])
        #expect(script.calls == 2)
    }

    @Test("A column fetch a refresh overtook leaves the cache and the fetch after the refresh alone")
    func overtakenColumnFetchLeavesTheRefreshedScopeAlone() async {
        let script = ScriptedFetch<[ColumnInfo]>(
            [
                .success([TestFixtures.makeColumnInfo(name: "before_refresh")]),
                .success([TestFixtures.makeColumnInfo(name: "after_refresh")]),
                .success([TestFixtures.makeColumnInfo(name: "unexpected_third_fetch")])
            ],
            holdingCalls: 2
        )
        let source = SQLSchemaProvider.ColumnMetadataSource(
            fetchColumns: { _, _ in try await script.fetch() },
            fetchAllColumns: { [:] }
        )
        let driver = MockDatabaseDriver()
        let provider = SQLSchemaProvider(metadataSource: source)
        await provider.resetForDatabase("db", tables: [], driver: driver)

        let overtaken = Task { await provider.getColumns(for: "orders").map(\.name) }
        await script.waitForCalls(1)
        await provider.resetForDatabase("db", tables: [], driver: driver)
        let current = Task { await provider.getColumns(for: "orders").map(\.name) }
        await script.waitForCalls(2)
        script.releaseNextHeldCall()
        let overtakenColumns = await overtaken.value

        let joining = Task { await provider.getColumns(for: "orders").map(\.name) }
        for _ in 0..<50 where script.calls < 3 {
            try? await Task.sleep(nanoseconds: 2_000_000)
        }
        script.releaseNextHeldCall()

        #expect(overtakenColumns == ["before_refresh"])
        #expect(await current.value == ["after_refresh"])
        #expect(await joining.value == ["after_refresh"])
        #expect(script.calls == 2)
    }
}

private final class ScriptedFetch<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private let answers: [Result<Value, any Error>]
    private let holdingCalls: Int
    private var startedCalls = 0
    private var arrivedCalls = 0
    private var heldCalls: [CheckedContinuation<Void, Never>] = []
    private var callWaiters: [(count: Int, continuation: CheckedContinuation<Void, Never>)] = []

    init(_ answers: [Result<Value, any Error>], holdingCalls: Int = 0) {
        self.answers = answers
        self.holdingCalls = holdingCalls
    }

    var calls: Int {
        lock.lock()
        defer { lock.unlock() }
        return arrivedCalls
    }

    func fetch() async throws -> Value {
        let index = reserveCall()
        let answer = answers[min(index, answers.count - 1)]
        if index < holdingCalls {
            await withCheckedContinuation { continuation in
                hold(continuation)
                noteArrival()
            }
        } else {
            noteArrival()
        }
        return try answer.get()
    }

    func waitForCalls(_ count: Int) async {
        await withCheckedContinuation { continuation in
            enqueueWaiter(count: count, continuation)
        }
    }

    func releaseNextHeldCall() {
        lock.lock()
        let held = heldCalls.isEmpty ? nil : heldCalls.removeFirst()
        lock.unlock()
        held?.resume()
    }

    private func reserveCall() -> Int {
        lock.lock()
        defer { lock.unlock() }
        let index = startedCalls
        startedCalls += 1
        return index
    }

    private func hold(_ continuation: CheckedContinuation<Void, Never>) {
        lock.lock()
        heldCalls.append(continuation)
        lock.unlock()
    }

    private func noteArrival() {
        lock.lock()
        arrivedCalls += 1
        let arrived = arrivedCalls
        let ready = callWaiters.filter { $0.count <= arrived }
        callWaiters.removeAll { $0.count <= arrived }
        lock.unlock()
        ready.forEach { $0.continuation.resume() }
    }

    private func enqueueWaiter(count: Int, _ continuation: CheckedContinuation<Void, Never>) {
        lock.lock()
        guard arrivedCalls < count else {
            lock.unlock()
            continuation.resume()
            return
        }
        callWaiters.append((count, continuation))
        lock.unlock()
    }
}

private actor SchemaSpellingLog {
    private(set) var spellings: [String] = []

    func append(_ spelling: String) {
        spellings.append(spelling)
    }
}
