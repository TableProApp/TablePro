//
//  QueryResultExportTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProTestSupport
import Testing
@testable import TablePro

@MainActor
struct QueryResultExportTests {
    private static func collect(_ stream: AsyncThrowingStream<PluginStreamElement, Error>) async throws -> [[PluginCellValue]] {
        var rows: [[PluginCellValue]] = []
        for try await element in stream {
            if case .rows(let batch) = element {
                rows.append(contentsOf: batch)
            }
        }
        return rows
    }

    private static func makeRows(_ pairs: [(String, String)], unloadedAt indices: Set<Int> = []) -> TableRows {
        let unloadedCells = Dictionary(uniqueKeysWithValues: indices.map { ($0, [1: 4_000]) })
        return TableRows.from(
            queryRows: pairs.map { [.text($0.0), .text($0.1)] },
            columns: ["id", "name"],
            columnTypes: [.integer(rawType: "INTEGER"), .text(rawType: "TEXT")],
            unloadedCells: unloadedCells
        )
    }

    @Test("QueryResultExportDataSource slices selected rows in display order and remaps unloaded indices")
    func slicesSelectedRowsAndRemapsUnloadedIndices() async throws {
        let tableRows = Self.makeRows(
            [("1", "a"), ("2", "placeholder-2"), ("3", "c"), ("4", "placeholder-4")],
            unloadedAt: [1, 3]
        )
        let firstSelected = tableRows.rows[1].id
        let secondSelected = tableRows.rows[3].id
        var requestedIDs: [RowID] = []
        let source = QueryResultExportDataSource(
            tableRows: tableRows,
            databaseType: .mysql,
            driver: nil,
            fillUnloaded: { pending in
                requestedIDs.append(contentsOf: pending.map(\.row.id))
                return Dictionary(uniqueKeysWithValues: pending.map { item in
                    let id = item.row.values[0].asText ?? ""
                    return (item.row.id, [1: PluginCellValue.text("loaded-\(id)")])
                })
            },
            selectedRowIDs: [secondSelected, firstSelected]
        )

        #expect(try await source.fetchApproximateRowCount(table: "t", databaseName: "") == 2)
        let exported = try await Self.collect(source.streamRows(table: "t", databaseName: ""))
        #expect(exported == [
            [.text("2"), .text("loaded-2")],
            [.text("4"), .text("loaded-4")],
        ])
        #expect(requestedIDs == [firstSelected, secondSelected])
    }

    @Test("QueryResultExportDataSource preserves masking when slicing selected rows")
    func preservesMaskingOnSelectedRows() async throws {
        let policy = MaskingPolicy(rules: [
            MaskingRule(pattern: "email", target: .column, style: .full),
        ])
        let masks = policy.columnMasks(table: "users", columns: ["id", "email"], typeNames: [nil, nil])
        let tableRows = TableRows.from(
            queryRows: [["1", "a@example.com"], ["2", "b@example.com"], ["3", "c@example.com"]],
            columns: ["id", "email"],
            columnTypes: [.integer(rawType: "INTEGER"), .text(rawType: "TEXT")],
            masks: masks
        )
        let source = QueryResultExportDataSource(
            tableRows: tableRows,
            databaseType: .mysql,
            driver: nil,
            selectedRowIDs: [tableRows.rows[1].id]
        )

        let exported = try await Self.collect(source.streamRows(table: "users", databaseName: ""))
        let expected: [[PluginCellValue]] = [[.text("2"), .text(MaskedValue.bullets)]]
        #expect(exported == expected)
    }

    @Test("MultiQueryResultExportDataSource routes streams and row counts per named result set")
    func multiResultSetDataSourceRoutesByName() async throws {
        let first = QueryResultExportDataSource(
            tableRows: Self.makeRows([("1", "alpha"), ("2", "beta")]),
            databaseType: .sqlite,
            driver: nil
        )
        let second = QueryResultExportDataSource(
            tableRows: Self.makeRows([("10", "gamma")]),
            databaseType: .sqlite,
            driver: nil
        )
        let multi = try MultiQueryResultExportDataSource(
            namedSources: [("Result 1", first), ("Result 2", second)]
        )

        #expect(try await multi.fetchApproximateRowCount(table: "Result 1", databaseName: "") == 2)
        #expect(try await multi.fetchApproximateRowCount(table: "Result 2", databaseName: "") == 1)
        #expect(try await Self.collect(multi.streamRows(table: "Result 1", databaseName: "")) == [
            [.text("1"), .text("alpha")],
            [.text("2"), .text("beta")],
        ])
        #expect(try await Self.collect(multi.streamRows(table: "Result 2", databaseName: "")) == [
            [.text("10"), .text("gamma")],
        ])
    }

    @Test("Table tab with more rows offers current page and streaming all-rows scopes without silent truncation")
    func tableTabPaginationBuildsExplicitScopes() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let rows = Self.makeRows([("1", "a"), ("2", "b")])
        var tab = QueryTab(title: "orders", query: "", tabType: .table, tableName: "orders")
        tab.pagination.pageSize = 2
        tab.pagination.totalRowCount = 10
        tab.pagination.isApproximateRowCount = false
        tab.filterState.applied = AppliedFilters(
            filters: [TableFilter(columnName: "name", filterOperator: .equal, value: "a")],
            logicMode: .and
        )
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab, rowIDs: [rows.rows[0].id])

        #expect(request.title == "orders")
        #expect(request.scopes.map(\.choice.id) == [
            QueryResultExportScopeID.selected,
            QueryResultExportScopeID.loaded,
            QueryResultExportScopeID.all,
        ])
        #expect(request.initialScopeId == QueryResultExportScopeID.all)
        #expect(request.scope(withId: QueryResultExportScopeID.all)?.choice.rowCount == 10)
        #expect(request.scope(withId: QueryResultExportScopeID.all)?.source.isStreaming == true)
        #expect(request.scope(withId: QueryResultExportScopeID.all)?.choice.notice == nil)
        #expect(request.scope(withId: QueryResultExportScopeID.loaded)?.choice.notice == nil)
    }

    @Test("Context-menu export with multiple selected rows defaults to selected scope")
    func contextMenuPrefersSelectedScope() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let rows = Self.makeRows([("1", "a"), ("2", "b"), ("3", "c")])
        let tab = QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query)
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab, rowIDs: [rows.rows[0].id, rows.rows[2].id])

        #expect(request.scopes.map(\.choice.id) == [
            QueryResultExportScopeID.selected,
            QueryResultExportScopeID.loaded,
        ])
        #expect(request.initialScopeId == QueryResultExportScopeID.selected)
        #expect(request.scope(withId: QueryResultExportScopeID.selected)?.choice.rowCount == 2)
    }

    @Test("Reading a cut result again masks by the grid's table and by column name", arguments: ["employees", nil] as [String?])
    func streamedQueryKeepsTheMaskTable(_ table: String?) {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let sql = "SELECT * FROM employees"
        let rows = TableRows.from(
            queryRows: [["1"]], columns: ["id"], columnTypes: [.integer(rawType: "INTEGER")], exportTable: table
        )
        let result = ResultSet(label: sql, tableRows: rows)
        result.origin = ResultOrigin(tableName: "another_name")
        var tab = QueryTab(title: "Results", query: sql, tabType: .query)
        tab.display.resultSets = [result]
        tab.display.activeResultSetId = result.id
        tab.pagination.hasMoreRows = true
        tab.pagination.setBaseQueryForMore(sql, parameterValues: nil)
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)
        #expect(request.initialScopeId == QueryResultExportScopeID.all)
        let scope = request.scope(withId: QueryResultExportScopeID.all)
        #expect(scope?.choice.noticeSeverity == .info)
        guard case .streamingQuery(let statement, let maskedAs, _)? = scope?.source else {
            Issue.record("Missing streaming scope")
            return
        }
        #expect(statement == sql)
        #expect(maskedAs == (table == nil ? [nil] : [table, nil]))
    }

    @Test("A cut result that can't be read again is offered as loaded rows, with a notice")
    func cutResultWithoutMoreToLoadIsPartial() throws {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .postgresql))
        let rows = Self.makeRows([("1", "a"), ("2", "b")])
        let result = ResultSet(label: "users", tableRows: rows)
        result.isTruncated = true
        var tab = QueryTab(title: "Query 1", query: "SELECT * FROM users", tabType: .query)
        tab.display.resultSets = [result]
        tab.display.activeResultSetId = result.id
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)

        #expect(request.scopes.map(\.choice.id) == [QueryResultExportScopeID.loaded])
        let loaded = try #require(request.scopes.first?.choice)
        #expect(loaded.title == "Loaded Rows (2)")
        #expect(loaded.notice != nil)
    }

    @Test("A masking rule saved while the sheet is open reaches the rows it holds")
    func laterRuleMasksHeldRows() throws {
        let rows = TableRows.from(
            queryRows: [["jane@example.com"]], columns: ["email"], columnTypes: [.text(rawType: "text")]
        )
        let policy = MaskingPolicy(rules: [MaskingRule(pattern: "users.email", style: .full)])
        let sets = QueryResultExportSource.resultSets([QueryResultExportNamedSet(name: "users", tableRows: rows)])

        guard case .rows(let held, _, _) = QueryResultExportSource.rows(rows).masked(by: policy, table: nil),
              case .resultSets(let named) = sets.masked(by: policy, table: nil),
              case .rows(let elsewhere, _, _) = QueryResultExportSource.rows(rows).masked(by: policy, table: "orders") else {
            Issue.record("The source changed kind")
            return
        }
        #expect(held.value(at: 0, column: 0) == .text(MaskedValue.bullets))
        #expect(named.first?.tableRows.value(at: 0, column: 0) == .text(MaskedValue.bullets))
        #expect(elsewhere.value(at: 0, column: 0) == .text("jane@example.com"))
    }

    @Test("Rows already loaded under the current rules are exported as the grid shows them")
    func currentRulesLeaveHeldRowsAlone() {
        let policy = MaskingPolicy(rules: [MaskingRule(pattern: "users.email", style: .full)])
        let rows = TableRows.from(
            queryRows: [["jane@example.com"]], columns: ["email"], columnTypes: [.text(rawType: "text")],
            exportPolicy: policy, exportTable: "orders"
        )
        guard case .rows(let held, _, _) = QueryResultExportSource.rows(rows).masked(by: policy, table: nil) else {
            Issue.record("The source changed kind")
            return
        }
        #expect(held.value(at: 0, column: 0) == .text("jane@example.com"))
    }

    @Test("Reading every row from the server says that unsaved changes stay behind")
    func unsavedChangesAreAnnounced() throws {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        var tab = QueryTab(title: "orders", query: "", tabType: .table, tableName: "orders")
        tab.pagination.pageSize = 2
        tab.pagination.totalRowCount = 10
        tab.pagination.isApproximateRowCount = false
        fixture.addTab(tab, rows: Self.makeRows([("1", "a"), ("2", "b")]))
        fixture.coordinator.changeManager(forTab: tab.id).hasChanges = true

        let request = fixture.coordinator.resultExportRequest(for: tab)
        let every = try #require(request.scope(withId: QueryResultExportScopeID.all)?.choice)
        #expect(every.notice != nil)
        #expect(every.noticeSeverity == .warning)
        #expect(request.scope(withId: QueryResultExportScopeID.loaded)?.choice.notice == nil)
    }

    @Test("Truncated parameterized query cannot stream again and warns about partial export")
    func nonRepeatableTruncatedQueryWarns() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .postgresql))
        let rows = Self.makeRows([("1", "a"), ("2", "b")])
        var tab = QueryTab(title: "Query 1", query: "SELECT * FROM t WHERE id = $1", tabType: .query)
        tab.pagination.hasMoreRows = true
        tab.pagination.setBaseQueryForMore(
            "SELECT * FROM t WHERE id = $1",
            parameterValues: [TypedParameterValue(text: "1", kind: nil)]
        )
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)

        #expect(request.scopes.map(\.choice.id) == [QueryResultExportScopeID.loaded])
        #expect(request.initialScopeId == QueryResultExportScopeID.loaded)
        #expect(request.scope(withId: QueryResultExportScopeID.loaded)?.choice.noticeSeverity == .warning)
        #expect(request.scope(withId: QueryResultExportScopeID.loaded)?.choice.notice != nil)
    }

    @Test("Query tab with multiple non-empty result sets offers an All result sets scope")
    func multipleResultSetsOfferCombinedScope() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let firstSet = ResultSet(label: "users", tableRows: Self.makeRows([("1", "a"), ("2", "b")]))
        let secondSet = ResultSet(label: "users", tableRows: Self.makeRows([("3", "c")]))
        var tab = QueryTab(title: "Query 1", query: "SELECT 1; SELECT 2;", tabType: .query)
        tab.display.resultSets = [firstSet, secondSet]
        tab.display.activeResultSetId = secondSet.id
        fixture.addTab(tab, rows: secondSet.tableRows)

        let request = fixture.coordinator.resultExportRequest(for: tab)

        let combined = request.scope(withId: QueryResultExportScopeID.allResultSets)
        #expect(combined != nil)
        #expect(combined?.choice.rowCount == 3)
        if case .resultSets(let sets)? = combined?.source {
            #expect(sets.count == 2)
            #expect(Set(sets.map(\.name)).count == 2)
        } else {
            Issue.record("Expected allResultSets scope to hold resultSets source")
        }
    }

    @Test("Exported result names never include SQL previews or comments")
    func exportNamesUseTableOriginsOrOrdinals() async throws {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let policy = MaskingPolicy(rules: [MaskingRule(pattern: "pin", target: .column, style: .full)])
        let rows = TableRows.from(
            queryRows: [["private"]], columns: ["pin"], columnTypes: [.text(rawType: "text")],
            masks: policy.columnMasks(table: nil, columns: ["pin"], typeNames: ["text"])
        )
        let sets = ["SELECT 'private' AS pin", "confidential comment", "RESULT_1", "a/b", "a_b"].map {
            ResultSet(label: $0, tableRows: rows)
        }
        for set in sets.dropFirst(2) {
            set.origin = ResultOrigin(tableName: set.label)
        }
        var tab = QueryTab(title: "Results", query: "", tabType: .query)
        tab.display.resultSets = sets
        tab.display.activeResultSetId = sets[0].id
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)
        let scope = try #require(request.scope(withId: QueryResultExportScopeID.allResultSets))
        guard case .resultSets(let named) = scope.source else {
            Issue.record("Missing result sets")
            return
        }
        #expect(named.map(\.name) == ["result_2", "result_3", "RESULT_1", "a/b", "a_b"])

        let plugins = try #require(Bundle.main.builtInPlugInsURL)
        for format in ["CSV", "JSON", "SQL"] {
            let bundle = try #require(Bundle(url: plugins.appendingPathComponent("\(format)Export.tableplugin")))
            let pluginType = try #require(bundle.principalClass as? any ExportFormatPlugin.Type)
            let plugin = pluginType.init()
            var config = ExportConfiguration()
            config.formatId = pluginType.formatId
            let service = ExportService(queryResultsDriver: nil, databaseType: .sqlite) { _ in plugin }
            let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: url) }
            try await service.exportQueryResultSets(named, config: config, to: url)
            let output = try String(contentsOf: url, encoding: .utf8)
            #expect(!output.contains("private"), "\(format)")
            #expect(!output.contains("confidential"), "\(format)")
            #expect(output.contains(MaskedValue.bullets), "\(format)")
            for set in named {
                if format == "SQL" {
                    #expect(output.contains("INSERT INTO `\(set.name)`"))
                } else {
                    #expect(output.contains(set.name), "\(format)")
                }
            }
        }
    }

    @Test("Table tab with approximate row count marks the all-rows count as approximate")
    func approximateTableTotalIsPreservedOnAllScope() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let rows = Self.makeRows([("1", "a"), ("2", "b")])
        var tab = QueryTab(title: "events", query: "", tabType: .table, tableName: "events")
        tab.pagination.pageSize = 2
        tab.pagination.totalRowCount = 5_000
        tab.pagination.isApproximateRowCount = true
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)

        let allScope = request.scope(withId: QueryResultExportScopeID.all)
        #expect(allScope?.choice.rowCount == nil)
        #expect(allScope?.choice.title.contains("~\(5_000.formatted())") == true)
    }

    @Test("Export request keeps the tab's database, schema, and temporary-table session binding")
    func requestPreservesTabExecutionScope() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(database: "db_b", type: .postgresql))
        let rows = Self.makeRows([("1", "a"), ("2", "b")])
        var tab = QueryTab(title: "temp_orders", query: "", tabType: .table, tableName: "temp_orders")
        tab.tableContext.databaseName = "db_a"
        tab.tableContext.schemaName = "analytics"
        tab.tableContext.isTemporary = true
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)

        #expect(request.executionScope?.database == "db_a")
        #expect(request.executionScope?.schema == "analytics")
        #expect(request.executionScope?.isSessionBound == true)
    }

    @Test("Active result set reads live buffer rows after releaseRows")
    func activeResultSetUsesLiveBufferRows() async throws {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let firstSet = ResultSet(label: "first", tableRows: Self.makeRows([("1", "old")]))
        let secondSet = ResultSet(label: "second", tableRows: Self.makeRows([("2", "other")]))
        var tab = QueryTab(title: "Query 1", query: "SELECT 1; SELECT 2;", tabType: .query)
        tab.display.resultSets = [firstSet, secondSet]
        tab.display.activeResultSetId = firstSet.id
        let liveRows = Self.makeRows([("10", "updated")])
        fixture.addTab(tab, rows: liveRows)
        firstSet.tableRows.releaseRows()

        let request = fixture.coordinator.resultExportRequest(for: tab)
        let combined = request.scope(withId: QueryResultExportScopeID.allResultSets)
        #expect(combined?.choice.rowCount == 2)
        if case .resultSets(let sets)? = combined?.source {
            #expect(sets.count == 2)
            #expect(sets[0].tableRows.materializedRow(at: 0)?.values.first == .text("10"))
            #expect(sets[1].tableRows.materializedRow(at: 0)?.values.first == .text("2"))
        } else {
            Issue.record("Expected allResultSets scope to hold live active rows")
        }
    }

    @Test("Multi-result-set scope warns when any included result set is truncated")
    func multipleResultSetsWarnWhenTruncated() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let firstSet = ResultSet(label: "users", tableRows: Self.makeRows([("1", "a")]))
        firstSet.isTruncated = true
        let secondSet = ResultSet(label: "orders", tableRows: Self.makeRows([("2", "b")]))
        secondSet.isTruncated = false
        var tab = QueryTab(title: "Query 1", query: "SELECT 1; SELECT 2;", tabType: .query)
        tab.display.resultSets = [firstSet, secondSet]
        tab.display.activeResultSetId = secondSet.id
        fixture.addTab(tab, rows: secondSet.tableRows)

        let request = fixture.coordinator.resultExportRequest(for: tab)
        let combined = request.scope(withId: QueryResultExportScopeID.allResultSets)
        #expect(combined?.choice.noticeSeverity == .warning)
        #expect(combined?.choice.notice != nil)
    }

    @Test("A menu opened on every loaded row starts at the loaded rows, and an empty target offers no selection")
    func menuTargetDecidesTheSelection() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let rows = Self.makeRows([("1", "a"), ("2", "b")])
        var tab = QueryTab(title: "orders", query: "", tabType: .table, tableName: "orders")
        tab.pagination.pageSize = 2
        tab.pagination.totalRowCount = 10
        tab.pagination.isApproximateRowCount = false
        fixture.addTab(tab, rows: rows)

        let fullPage = fixture.coordinator.resultExportRequest(for: tab, rowIDs: [rows.rows[0].id, rows.rows[1].id])
        #expect(fullPage.initialScopeId == QueryResultExportScopeID.loaded)

        let explicitEmpty = fixture.coordinator.resultExportRequest(for: tab, rowIDs: [])
        #expect(explicitEmpty.scope(withId: QueryResultExportScopeID.selected) == nil)
    }

    @Test("Unique result-set names avoid collisions across users, users, and users (2)")
    func uniqueSetNamesAvoidCollisions() async throws {
        let names = QueryResultExportRequest.uniqueSetNames(for: ["users", "users", "users (2)"])
        #expect(names.count == 3)
        #expect(Set(names).count == 3)

        let multi = try MultiQueryResultExportDataSource(
            namedSources: [
                (names[0], QueryResultExportDataSource(tableRows: Self.makeRows([("1", "first")]), databaseType: .sqlite, driver: nil)),
                (names[1], QueryResultExportDataSource(tableRows: Self.makeRows([("2", "second")]), databaseType: .sqlite, driver: nil)),
                (names[2], QueryResultExportDataSource(tableRows: Self.makeRows([("3", "third")]), databaseType: .sqlite, driver: nil)),
            ]
        )

        #expect(try await Self.collect(multi.streamRows(table: names[0], databaseName: "")) == [[.text("1"), .text("first")]])
        #expect(try await Self.collect(multi.streamRows(table: names[1], databaseName: "")) == [[.text("2"), .text("second")]])
        #expect(try await Self.collect(multi.streamRows(table: names[2], databaseName: "")) == [[.text("3"), .text("third")]])
    }

    @Test("Streaming export scope carries table generated columns")
    func streamingScopeCarriesGeneratedColumns() {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        var rows = Self.makeRows([("1", "a"), ("2", "b")])
        rows.generatedColumns = ["full_name"]
        var tab = QueryTab(title: "people", query: "", tabType: .table, tableName: "people")
        tab.pagination.pageSize = 2
        tab.pagination.totalRowCount = 10
        tab.pagination.isApproximateRowCount = false
        fixture.addTab(tab, rows: rows)

        let request = fixture.coordinator.resultExportRequest(for: tab)
        if case .streamingQuery(_, _, let generatedColumns)? = request.scope(withId: QueryResultExportScopeID.all)?.source {
            #expect(generatedColumns == ["full_name"])
        } else {
            Issue.record("Expected streamingQuery source carrying generated columns")
        }
    }
}
