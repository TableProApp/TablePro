//
//  TableTransferSessionTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct TableTransferSessionTests {
    private struct Unreadable: LocalizedError {
        var errorDescription: String? { "The server closed the connection." }
    }

    private final class Server {
        var isDown = true
    }

    private static let source = endpoint("events", type: .mongodb)
    private static let warehouse = endpoint("archive", type: .mysql)

    private static func endpoint(
        _ database: String,
        type: DatabaseType,
        connectionId: UUID = UUID(),
        schema: String? = nil,
        safeMode: SafeModeLevel = .silent
    ) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: connectionId, database: database, schema: schema),
            connectionName: database,
            databaseType: type,
            safeModeLevel: safeMode,
            color: .blue
        )
    }

    // `columns` answers for a table on one database.
    private static func session(
        source: DatabaseEndpoint? = nil,
        schemas: [String] = [],
        tables: @escaping @MainActor (String?) throws -> [String] = { _ in ["clicks", "orders", "users"] },
        columns: @escaping @MainActor (String, String) -> [String] = { _, _ in ["id", "name"] },
        generated: Set<String> = []
    ) -> TableTransferSession {
        let source = source ?? Self.source
        return TableTransferSession(
            source: source,
            sourceConnection: DatabaseConnection(
                id: source.connectionId, name: source.connectionName, type: source.databaseType
            ),
            reader: TableTransferSession.Reader(
                schemas: { _, _ in schemas },
                tables: { scope, _ in
                    let names = try tables(scope.schema)
                    return names.map { TableInfo(name: $0, type: .table, rowCount: nil) }
                        + [TableInfo(name: "recent", type: .view, rowCount: nil)]
                },
                columns: { table, scope in
                    columns(table, scope.database).map {
                        PluginColumnInfo(name: $0, dataType: "TEXT", isGenerated: generated.contains($0))
                    }
                }
            )
        )
    }

    private static func ticked(_ names: String..., schema: String? = nil) -> [ObjectCopySelection] {
        names.map { ObjectCopySelection(kind: .table, name: $0, schema: schema) }
    }

    @Test("The list holds the tables with rows, and the ones the sheet was opened on are ticked")
    func ticksTheTablesHandedOver() async {
        let transfer = Self.session()
        await transfer.adopt(TableTransferInput(seed: Self.ticked("orders"), target: nil))

        #expect(transfer.tables.map(\.name) == ["clicks", "orders", "users"])
        #expect(transfer.tickedTables.map(\.name) == ["orders"])
        #expect(!transfer.isLoadingTables)
    }

    @Test("Select All ticks what the search shows and leaves the rest as it was")
    func selectAllActsOnTheSearch() async {
        let transfer = Self.session()
        await transfer.adopt(TableTransferInput(seed: Self.ticked("orders"), target: nil))
        #expect(transfer.allShownTicked == nil)

        transfer.searchText = "click"
        #expect(transfer.allShownTicked == false)
        transfer.toggleAllShown()
        #expect(transfer.tickedTables.map(\.name) == ["clicks", "orders"])

        transfer.toggleAllShown()
        #expect(transfer.tickedTables.map(\.name) == ["orders"])

        transfer.searchText = ""
        transfer.toggleAllShown()
        #expect(transfer.tickedTables.count == 3)
        #expect(transfer.allShownTicked == true)
    }

    @Test("Copy waits for a table and a target it may write to, on another connection")
    func refusesWhatItCannotCopy() async {
        let transfer = Self.session()
        await transfer.adopt(TableTransferInput(seed: [], target: Self.warehouse))
        #expect(!transfer.canCopy)
        #expect(transfer.disabledReason != nil)

        let seed = Self.ticked("orders")
        await transfer.adopt(TableTransferInput(seed: seed, target: nil))
        #expect(!transfer.canCopy)

        let sameConnection = Self.endpoint("other", type: .mongodb, connectionId: Self.source.connectionId)
        await transfer.adopt(TableTransferInput(seed: seed, target: sameConnection))
        #expect(transfer.disabledReason?.contains(Self.source.connectionName) == true)

        let readOnly = Self.endpoint("replica", type: .mysql, safeMode: .readOnly)
        await transfer.adopt(TableTransferInput(seed: seed, target: readOnly))
        #expect(!transfer.canCopy)

        await transfer.adopt(TableTransferInput(seed: seed, target: Self.warehouse))
        #expect(transfer.disabledReason == nil)
        #expect(transfer.canCopy)
    }

    @Test("A generated column of the destination is not written to")
    func generatedTargetColumnIsNotMapped() async {
        let transfer = Self.session(columns: { _, _ in ["n", "doubled"] }, generated: ["doubled"])
        await transfer.adopt(TableTransferInput(seed: Self.ticked("orders"), target: Self.warehouse))
        #expect(transfer.mapping(for: "orders") == ["n": "n"])
        #expect(transfer.match(for: "orders") == .mapped(count: 1, skipped: 1))
    }

    @Test("Each ticked table says how its columns pair, and a new target pairs them again")
    func matchesColumnsPerTarget() async {
        let other = Self.endpoint("reporting", type: .mysql)
        let transfer = Self.session(columns: { table, database in
            switch (table, database) {
            case ("orders", "archive"): return ["id"]
            case ("clicks", "archive"): return ["at"]
            case ("users", "archive"): return []
            default: return ["id", "name"]
            }
        })
        let seed = Self.ticked("orders", "clicks", "users")
        await transfer.adopt(TableTransferInput(seed: seed, target: nil))
        #expect(transfer.match(for: "orders") == .noTarget)

        await transfer.adopt(TableTransferInput(seed: seed, target: Self.warehouse))
        #expect(transfer.match(for: "orders") == .mapped(count: 1, skipped: 1))
        #expect(transfer.match(for: "clicks") == .noColumns)
        #expect(transfer.match(for: "users") == .noTable)

        transfer.setMapping(["name": "id"], for: "orders")
        #expect(transfer.mapping(for: "orders") == ["name": "id"])

        await transfer.adopt(TableTransferInput(seed: seed, target: other))
        #expect(transfer.mapping(for: "orders") == ["id": "id", "name": "name"])
    }

    @Test("The rows go to the schema picked, and a table with no matching column stops the copy")
    func requestNamesThePickedSchema() async throws {
        let target = Self.endpoint("app", type: .postgresql, schema: "sales")
        let transfer = Self.session(columns: { table, database in
            table == "clicks" && database == "app" ? ["at"] : ["id", "name"]
        })
        await transfer.adopt(TableTransferInput(seed: Self.ticked("orders"), target: target))
        let request = try #require(transfer.request(to: target))
        #expect(request.destinationSchema == "sales")
        #expect(request.objects.map(\.name) == ["orders"])
        #expect(request.columnMapping == ["orders": ["id": "id", "name": "name"]])

        await transfer.adopt(TableTransferInput(seed: Self.ticked("orders", "clicks"), target: target))
        #expect(transfer.request(to: target) == nil)
        #expect(transfer.errorMessage?.contains("clicks") == true)
    }

    @Test("A source that spans schemas opens on the ticked tables' own, and the other one ticks its tables too")
    func readsOneSchemaAtATime() async {
        let source = Self.endpoint("app", type: .postgresql)
        let transfer = Self.session(
            source: source,
            schemas: ["audit", "public"],
            tables: { $0 == "audit" ? ["events"] : ["people", "events"] }
        )
        let seed = Self.ticked("events", schema: "audit") + Self.ticked("people", schema: "public")
        await transfer.adopt(TableTransferInput(seed: seed, target: nil))
        #expect(transfer.sourceSchema == "audit")
        #expect(transfer.tickedTables.map(\.name) == ["events"])

        transfer.chooseSourceSchema("public")
        await transfer.loadTables()
        #expect(transfer.tables.map(\.name) == ["people", "events"])
        #expect(transfer.tickedTables.map(\.name) == ["people"])
    }

    @Test("A list that cannot be read says why, and Try Again reads it")
    func failedListCanBeReadAgain() async {
        let server = Server()
        let transfer = Self.session(tables: { _ in
            if server.isDown { throw Unreadable() }
            return ["orders"]
        })
        await transfer.adopt(TableTransferInput(seed: Self.ticked("orders"), target: Self.warehouse))
        #expect(transfer.tableListError == "The server closed the connection.")
        #expect(!transfer.canCopy)

        server.isDown = false
        await transfer.loadTables()
        #expect(transfer.tableListError == nil)
        #expect(transfer.canCopy)
    }
}
