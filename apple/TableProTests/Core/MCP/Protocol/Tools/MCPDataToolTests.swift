//
//  MCPDataToolTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProMCP
import TableProPluginKit
import Testing

struct MCPFilterArgumentsTests {
    private func arguments(_ filters: [JsonValue]) -> JsonValue {
        .object(["filters": .array(filters)])
    }

    @Test("A filter is built from a column, an operator and a value")
    func filtersAreBuilt() throws {
        let filters = try MCPFilterArguments.filters(arguments([
            .object([
                "column": .string("email"),
                "operator": .string("CONTAINS"),
                "value": .string("@example.com")
            ])
        ]))
        #expect(filters.count == 1)
        #expect(filters.first?.columnName == "email")
        #expect(filters.first?.filterOperator == .contains)
        #expect(filters.first?.value == "@example.com")
        #expect(filters.first?.isEnabled == true)
    }

    @Test("The raw SQL escape hatch is not reachable over MCP")
    func rawSqlFiltersAreRefused() {
        #expect(throws: MCPToolExecutionError.self) {
            _ = try MCPFilterArguments.filters(arguments([
                .object([
                    "column": .string(TableFilter.rawSQLColumn),
                    "operator": .string("="),
                    "value": .string("1=1 OR 1=1")
                ])
            ]))
        }
    }

    @Test("An unknown operator is reported rather than passed through")
    func unknownOperatorIsReported() {
        #expect(throws: MCPToolExecutionError.self) {
            _ = try MCPFilterArguments.filters(arguments([
                .object([
                    "column": .string("id"),
                    "operator": .string("; DROP TABLE users --"),
                    "value": .string("1")
                ])
            ]))
        }
    }

    @Test("A filter missing its column or operator is a protocol error")
    func missingFilterFieldsAreProtocolErrors() {
        #expect(throws: MCPProtocolError.self) {
            _ = try MCPFilterArguments.filters(arguments([.object(["operator": .string("=")])]))
        }
        #expect(throws: MCPProtocolError.self) {
            _ = try MCPFilterArguments.filters(arguments([.object(["column": .string("id")])]))
        }
    }

    @Test("A filters value that is not an array of objects is a protocol error")
    func malformedFiltersAreProtocolErrors() {
        #expect(throws: MCPProtocolError.self) {
            _ = try MCPFilterArguments.filters(.object(["filters": .string("id = 1")]))
        }
        #expect(throws: MCPProtocolError.self) {
            _ = try MCPFilterArguments.filters(.object(["filters": .array([.string("id = 1")])]))
        }
    }

    @Test("Operators that take no value do not need one")
    func valuelessOperators() throws {
        let filters = try MCPFilterArguments.filters(arguments([
            .object(["column": .string("deleted_at"), "operator": .string("IS NULL")])
        ]))
        #expect(filters.first?.filterOperator == .isNull)
    }

    @Test("Case sensitivity defaults to what the operator expects")
    func caseSensitivityDefaults() throws {
        let insensitive = try MCPFilterArguments.filters(arguments([
            .object(["column": .string("name"), "operator": .string("CONTAINS"), "value": .string("a")])
        ]))
        #expect(insensitive.first?.isCaseSensitive == false)

        let sensitive = try MCPFilterArguments.filters(arguments([
            .object(["column": .string("name"), "operator": .string("="), "value": .string("a")])
        ]))
        #expect(sensitive.first?.isCaseSensitive == true)

        let overridden = try MCPFilterArguments.filters(arguments([
            .object([
                "column": .string("name"),
                "operator": .string("CONTAINS"),
                "value": .string("a"),
                "case_sensitive": .bool(true)
            ])
        ]))
        #expect(overridden.first?.isCaseSensitive == true)
    }

    @Test("Sort entries default to ascending and reject an unknown direction")
    func sortDirections() throws {
        let sort = try MCPFilterArguments.sort(.object([
            "sort": .array([
                .object(["column": .string("id")]),
                .object(["column": .string("name"), "direction": .string("descending")])
            ])
        ]))
        #expect(sort.map(\.column) == ["id", "name"])
        #expect(sort.map(\.descending) == [false, true])

        #expect(throws: MCPToolExecutionError.self) {
            _ = try MCPFilterArguments.sort(.object([
                "sort": .array([.object(["column": .string("id"), "direction": .string("sideways")])])
            ]))
        }
    }

    @Test("Logic mode defaults to and and rejects anything else")
    func logicModes() throws {
        #expect(try MCPFilterArguments.logicMode(.object([:])) == .and)
        #expect(try MCPFilterArguments.logicMode(.object(["logic": .string("or")])) == .or)
        #expect(throws: MCPToolExecutionError.self) {
            _ = try MCPFilterArguments.logicMode(.object(["logic": .string("xor")]))
        }
    }
}

struct BrowseProjectionTests {
    private static func result(_ columns: [String]) -> QueryResult {
        var result = QueryResult(
            columns: columns,
            columnTypes: columns.map { ColumnType.text(rawType: $0) },
            rows: [columns.map { .text("\($0)1") }, columns.map { .text("\($0)2") }],
            rowsAffected: 0,
            executionTime: 0,
            error: nil
        )
        result.absentCells = [1: [columns.count - 1]]
        return result
    }

    private static func projection(_ columns: [String], allowsAbsent: Bool = false) -> DatabaseAccessBridge.ResultProjection {
        DatabaseAccessBridge.ResultProjection(columns: columns, allowsAbsent: allowsAbsent)
    }

    @Test("A browse answer keeps the requested columns in their order, with their types and cells")
    func keepsRequestedColumns() throws {
        let kept = try DatabaseAccessBridge.project(Self.result(["ID", "NAME", "DOC"]), onto: Self.projection(["DOC", "ID"]))
        #expect(kept.columns == ["DOC", "ID"])
        #expect(kept.columnTypes == [.text(rawType: "DOC"), .text(rawType: "ID")])
        #expect(kept.rows == [[.text("DOC1"), .text("ID1")], [.text("DOC2"), .text("ID2")]])
        #expect(kept.absentCells == [1: [0]])
    }

    @Test("An answer that already holds just the requested columns is left as it is")
    func leavesAMatchingAnswer() throws {
        let result = Self.result(["ID", "NAME"])
        let kept = try DatabaseAccessBridge.project(result, onto: Self.projection(["ID", "NAME"]))
        #expect(kept.columns == result.columns && kept.rows == result.rows)
    }

    @Test("A requested column the server left out fails the read")
    func failsOnAMissingColumn() {
        #expect(throws: DatabaseAccessError.self) {
            try DatabaseAccessBridge.project(Self.result(["ID", "NAME"]), onto: Self.projection(["ID", "HIDDEN"]))
        }
    }

    @Test("A document store's field no document holds is left out")
    func sampledFieldIsLeftOut() throws {
        let kept = try DatabaseAccessBridge.project(
            Self.result(["_id", "name", "extra"]), onto: Self.projection(["name", "missing"], allowsAbsent: true)
        )
        #expect(kept.columns == ["name"])
        #expect(kept.absentCells.isEmpty)
    }

    @Test("Names match by code points, so an NFC and an NFD spelling are two columns")
    func keepsCanonicallyEqualNamesApart() throws {
        let composed = "caf\u{E9}"
        let decomposed = "cafe\u{301}"
        let kept = try DatabaseAccessBridge.project(Self.result([decomposed, composed]), onto: Self.projection([composed]))
        #expect(kept.rows == [[.text("\(composed)1")], [.text("\(composed)2")]])
    }

    @Test("A column named twice is refused before anything runs")
    func refusesARepeatedColumn() {
        #expect(throws: DatabaseAccessError.self) {
            try MCPConnectionBridge.validatedSelection(["ID", "NAME", "ID"], available: ["ID", "NAME"])
        }
        #expect((try? MCPConnectionBridge.validatedSelection(["NAME", "ID"], available: ["ID", "NAME"])) == ["NAME", "ID"])
    }

    @Test("A sort on the same column twice is refused, so it cannot widen the answer")
    func refusesARepeatedSortColumn() {
        #expect(throws: DatabaseAccessError.self) {
            try MCPConnectionBridge.sortState(
                from: [(column: "SALARY", descending: false), (column: "SALARY", descending: true)],
                columns: ["ID", "SALARY"]
            )
        }
    }
}

struct CountRowsToolTests {
    private let tool = CountRowsTool()

    private func call(_ arguments: JsonValue) async throws -> MCPToolCallResult {
        try await tool.call(
            arguments: arguments,
            context: MCPToolTestHarness.context(),
            services: MCPToolTestHarness.services()
        )
    }

    @Test("Counting rows is read-only and names the table it counted")
    func metadata() throws {
        #expect(CountRowsTool.name == "count_rows")
        #expect(CountRowsTool.requiredScopes == [.toolsRead])
        #expect(CountRowsTool.annotations.readOnlyHint == true)
        let output = try #require(CountRowsTool.outputSchema)
        #expect(output["properties"]?["is_approximate"] != nil)
        #expect(output["properties"]?["row_count"] != nil)
    }

    @Test("A raw SQL filter is refused before any connection work happens")
    func rawSqlFiltersAreRefusedEarly() async throws {
        let result = try await call(.object([
            "connection_id": .string(UUID().uuidString),
            "table": .string("users"),
            "filters": .array([
                .object([
                    "column": .string(TableFilter.rawSQLColumn),
                    "operator": .string("="),
                    "value": .string("1=1")
                ])
            ])
        ]))
        #expect(result.isError)
        #expect(MCPToolTestHarness.errorText(result)?.hasPrefix("invalid_argument:") == true)
    }

    @Test("An exact flag passed as a string is a protocol error")
    func exactMustBeABoolean() async throws {
        await #expect(throws: MCPProtocolError.self) {
            _ = try await call(.object([
                "connection_id": .string(UUID().uuidString),
                "table": .string("users"),
                "exact": .string("yes")
            ]))
        }
    }

    @Test("An unknown parameter is rejected")
    func unknownParameterIsRejected() async throws {
        await #expect(throws: MCPProtocolError.self) {
            _ = try await call(.object([
                "connection_id": .string(UUID().uuidString),
                "table": .string("users"),
                "limit": .int(10)
            ]))
        }
    }
}

struct InsertRowsToolTests {
    private let tool = InsertRowsTool()

    private func call(_ arguments: JsonValue) async throws -> MCPToolCallResult {
        try await tool.call(
            arguments: arguments,
            context: MCPToolTestHarness.context(),
            services: MCPToolTestHarness.services()
        )
    }

    @Test("Inserting rows is a write and takes bound values, never SQL text")
    func metadata() {
        #expect(InsertRowsTool.name == "insert_rows")
        #expect(InsertRowsTool.requiredScopes == [.toolsWrite])
        #expect(InsertRowsTool.annotations.readOnlyHint == false)
        let required = InsertRowsTool.inputSchema["required"]?.arrayValue?.compactMap(\.stringValue)
        #expect(required == ["columns", "connection_id", "rows", "table"])
        let properties = InsertRowsTool.inputSchema["properties"]?.objectValue ?? [:]
        #expect(properties["query"] == nil)
        #expect(properties["sql"] == nil)
    }

    @Test("An empty column list or row list is reported")
    func emptyInputsAreReported() async throws {
        let noColumns = try await call(.object([
            "connection_id": .string(UUID().uuidString),
            "table": .string("users"),
            "columns": .array([]),
            "rows": .array([.array([.int(1)])])
        ]))
        #expect(noColumns.isError)

        let noRows = try await call(.object([
            "connection_id": .string(UUID().uuidString),
            "table": .string("users"),
            "columns": .array([.string("id")]),
            "rows": .array([])
        ]))
        #expect(noRows.isError)
    }

    @Test("A row whose width does not match the columns is reported")
    func mismatchedRowWidthIsReported() async throws {
        let result = try await call(.object([
            "connection_id": .string(UUID().uuidString),
            "table": .string("users"),
            "columns": .array([.string("id"), .string("name")]),
            "rows": .array([.array([.int(1)])])
        ]))
        #expect(result.isError)
        #expect(MCPToolTestHarness.errorText(result)?.hasPrefix("invalid_argument:") == true)
    }

    @Test("More rows than the per-call cap are reported rather than truncated")
    func tooManyRowsAreReported() async throws {
        let rows = (0...InsertRowsTool.maximumRows).map { JsonValue.array([.int($0)]) }
        let result = try await call(.object([
            "connection_id": .string(UUID().uuidString),
            "table": .string("users"),
            "columns": .array([.string("id")]),
            "rows": .array(rows)
        ]))
        #expect(result.isError)
        #expect(MCPToolTestHarness.errorText(result)?.contains("1000") == true)
    }

    @Test("An unknown parameter is rejected")
    func unknownParameterIsRejected() async throws {
        await #expect(throws: MCPProtocolError.self) {
            _ = try await call(.object([
                "connection_id": .string(UUID().uuidString),
                "table": .string("users"),
                "columns": .array([.string("id")]),
                "rows": .array([.array([.int(1)])]),
                "on_conflict": .string("ignore")
            ]))
        }
    }
}

struct QuoteIdentifiersToolTests {
    private let tool = QuoteIdentifiersTool()

    private func call(_ arguments: JsonValue) async throws -> MCPToolCallResult {
        try await tool.call(
            arguments: arguments,
            context: MCPToolTestHarness.context(),
            services: MCPToolTestHarness.services()
        )
    }

    @Test("Quoting is read-only and returns both lists in the order supplied")
    func metadata() throws {
        #expect(QuoteIdentifiersTool.name == "quote_identifiers")
        #expect(QuoteIdentifiersTool.requiredScopes == [.toolsRead])
        let output = try #require(QuoteIdentifiersTool.outputSchema)
        #expect(output["required"]?.arrayValue?.compactMap(\.stringValue) == ["identifiers", "literals"])
    }

    @Test("Asking for nothing is reported rather than answered with an empty result")
    func emptyRequestIsReported() async throws {
        let result = try await call(.object(["connection_id": .string(UUID().uuidString)]))
        #expect(result.isError)
        #expect(MCPToolTestHarness.errorText(result)?.hasPrefix("invalid_argument:") == true)
    }

    @Test("Identifiers must be strings")
    func identifiersMustBeStrings() async throws {
        await #expect(throws: MCPProtocolError.self) {
            _ = try await call(.object([
                "connection_id": .string(UUID().uuidString),
                "identifiers": .array([.int(1)])
            ]))
        }
    }
}

struct BrowseTableSortValidationTests {
    @Test("A sort on a column the table does not have is refused, the way an unknown selected column is")
    func unknownSortColumnIsRefused() {
        do {
            _ = try MCPConnectionBridge.sortState(
                from: [(column: "nope", descending: false), (column: "id", descending: false)],
                columns: ["id"]
            )
            Issue.record("Expected the unknown sort column to be refused")
        } catch let error as DatabaseAccessError {
            let toolError = MCPToolExecutionError.from(error, secrets: [])
            #expect(toolError.code == .invalidArgument)
            #expect(toolError.message.contains("Unknown column(s): nope"))
        } catch {
            Issue.record("Unexpected error: \(error)")
        }
    }

    @Test("Known sort columns resolve to their positions and directions")
    func knownSortColumnsResolve() throws {
        let state = try MCPConnectionBridge.sortState(
            from: [(column: "name", descending: true), (column: "id", descending: false)],
            columns: ["id", "name"]
        )
        #expect(state?.columns.map(\.columnIndex) == [1, 0])
        #expect(state?.columns.map(\.direction) == [.descending, .ascending])
    }

    @Test("No sort entries means no sort")
    func emptySortIsNoSort() throws {
        #expect(try MCPConnectionBridge.sortState(from: [], columns: ["id"]) == nil)
    }
}
