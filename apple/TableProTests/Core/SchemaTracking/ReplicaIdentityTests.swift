//
//  ReplicaIdentityTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class CatalogDriver: PluginDriverStub, @unchecked Sendable {
    var knowsReplicaIdentity = true
    var identities: [[String]] = []
    var notNull: [String] = []
    private(set) var queries: [String] = []

    var supportsSchemas: Bool { true }
    var currentSchema: String? { "sales" }

    func ping() async throws {}

    func execute(query: String) async throws -> PluginQueryResult {
        queries.append(query)
        let rows: [[String]]
        if query.contains("'indisreplident'") {
            rows = knowsReplicaIdentity ? [["1"]] : []
        } else if query.contains("WITH RECURSIVE") {
            rows = identities
        } else {
            rows = notNull.map { [$0] }
        }
        return PluginQueryResult(
            columns: [], columnTypeNames: [], rows: rows.map { $0.map(PluginCellValue.text) }, rowsAffected: 0, executionTime: 0
        )
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await execute(query: query)
    }
}

@MainActor
struct ReplicaIdentityTests {
    private static let own = ["ix_ref", "sales", "orders", "own"]

    private static func index(
        _ name: String,
        columns: [String] = ["ref"],
        isUnique: Bool = true,
        filter: String? = nil,
        expressions: [String] = []
    ) -> EditableIndexDefinition {
        EditableIndexDefinition(
            id: UUID(), name: name, columns: columns, type: .btree, isUnique: isUnique, isPrimary: false, comment: nil,
            whereClause: filter, expressions: expressions
        )
    }

    private static func column(_ name: String, isNullable: Bool) -> EditableColumnDefinition {
        var column = EditableColumnDefinition.placeholder()
        column.name = name
        column.isNullable = isNullable
        return column
    }

    private static func plan(
        _ changes: [SchemaChange],
        on driver: CatalogDriver,
        type: DatabaseType = .postgresql,
        schema: String? = "sales"
    ) async throws -> ReplicaIdentity.Plan? {
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: driver)
        let identity = try await ReplicaIdentity.read(
            table: "orders", schema: schema, changes: changes.flatMap(SchemaOperationRefusal.operations(for:)), driver: adapter
        )
        return try await identity?.plan(for: changes, driver: adapter)
    }

    private static func driver(_ identities: [[String]] = [own], notNull: [String] = ["id", "ref"]) -> CatalogDriver {
        let driver = CatalogDriver()
        driver.identities = identities
        driver.notNull = notNull
        return driver
    }

    @Test("A changed index stays the table's replica identity, under its new name too")
    func changedIndexStaysTheIdentity() async throws {
        let renamed = try await Self.plan(
            [.modifyIndex(old: Self.index("ix_ref"), new: Self.index("ix_new", columns: ["ref", "id"]))], on: Self.driver()
        )
        let sql = try #require(renamed?.statement?.sql)
        #expect(sql.contains("ALTER TABLE ONLY "))
        #expect(sql.contains("sales"))
        #expect(sql.contains("orders"))
        #expect(sql.contains(" REPLICA IDENTITY USING INDEX "))
        #expect(sql.contains("ix_new"))
        #expect(sql.hasSuffix(";"))
        #expect(renamed?.warning == nil)

        let replaced = try await Self.plan(
            [.deleteIndex(Self.index("ix_ref")), .addIndex(Self.index("ix_ref", columns: ["id"]))], on: Self.driver()
        )
        #expect(replaced?.statement?.sql.contains("ix_ref") == true)
    }

    @Test("An index that isn't the replica identity is changed without a word")
    func otherIndexesAreLeftAlone() async throws {
        let plan = try await Self.plan([.modifyIndex(old: Self.index("ix_other"), new: Self.index("ix_other"))], on: Self.driver())
        #expect(plan?.statement == nil)
        #expect(plan?.warning == nil)
    }

    @Test("A change the server wouldn't take as replica identity is refused, with the way out")
    func refusesWhatCannotBeTheIdentity() async throws {
        let edits = [
            Self.index("ix_ref", isUnique: false),
            Self.index("ix_ref", filter: "ref > 0"),
            Self.index("ix_ref", columns: ["lower(ref)"], expressions: ["lower(ref)"]),
            Self.index("ix_ref", columns: ["ref", "note"])
        ]
        for edit in edits {
            let error = await #expect(throws: SchemaOperationRefusedError.self) {
                _ = try await Self.plan([.modifyIndex(old: Self.index("ix_ref"), new: edit)], on: Self.driver())
            }
            #expect(error?.reason.contains("ix_ref") == true)
            #expect(error?.reason.contains("REPLICA IDENTITY FULL") == true)
        }
    }

    @Test("The same save's column changes count")
    func columnChangesCount() async throws {
        let edit = SchemaChange.modifyIndex(old: Self.index("ix_ref"), new: Self.index("ix_ref", columns: ["code"]))
        let required = SchemaChange.modifyColumn(
            old: Self.column("code", isNullable: true), new: Self.column("code", isNullable: false)
        )
        #expect(try await Self.plan([required, edit], on: Self.driver())?.statement != nil)
        let optional = SchemaChange.modifyColumn(
            old: Self.column("ref", isNullable: false), new: Self.column("ref", isNullable: true)
        )
        await #expect(throws: SchemaOperationRefusedError.self) {
            _ = try await Self.plan(
                [optional, .modifyIndex(old: Self.index("ix_ref"), new: Self.index("ix_ref", columns: ["ref"]))], on: Self.driver()
            )
        }
        #expect(ReplicaIdentity.notNullColumns(["a", "b"], after: [
            .modifyColumn(old: Self.column("a", isNullable: false), new: Self.column("b", isNullable: false)),
            .modifyColumn(old: Self.column("b", isNullable: false), new: Self.column("a", isNullable: false)),
            .addColumn(Self.column("c", isNullable: false)), .modifyPrimaryKey(old: [], new: ["d"])
        ]) == ["a", "b", "c", "d"])
    }

    @Test("An index that holds a partition's replica identity is refused, since the server names the new one itself")
    func refusesAPartitionsIdentity() async throws {
        let driver = Self.driver([Self.own, ["ix_ref", "sales", "orders_2026", "partition"]])
        let error = await #expect(throws: SchemaOperationRefusedError.self) {
            _ = try await Self.plan([.modifyIndex(old: Self.index("ix_ref"), new: Self.index("ix_ref"))], on: driver)
        }
        #expect(error?.reason.contains("orders_2026") == true)
    }

    @Test("Deleting the replica identity says what fails without one")
    func deletingWarns() async throws {
        let plan = try await Self.plan([.deleteIndex(Self.index("ix_ref"))], on: Self.driver())
        #expect(plan?.statement == nil)
        #expect(plan?.warning?.contains("UPDATE and DELETE") == true)
    }

    @Test("The server is asked only for an index change, and only where it has a replica identity")
    func asksOnlyWhereItCounts() async throws {
        let change = SchemaChange.modifyIndex(old: Self.index("ix_ref"), new: Self.index("ix_ref"))
        for type in [DatabaseType.cockroachdb, .redshift, .mysql] {
            let driver = Self.driver()
            #expect(try await Self.plan([change], on: driver, type: type) == nil)
            #expect(driver.queries.isEmpty)
        }
        let added = Self.driver()
        #expect(try await Self.plan([.addIndex(Self.index("ix_new"))], on: added) == nil)
        #expect(added.queries.isEmpty)

        let older = Self.driver()
        older.knowsReplicaIdentity = false
        #expect(try await Self.plan([change], on: older) == nil)
        #expect(older.queries.count == 1)
    }

    @Test("The table is looked for in the save's schema, or the driver's own")
    func readsTheRightTable() async throws {
        let driver = Self.driver([])
        _ = try await Self.plan([.deleteIndex(Self.index("ix_ref"))], on: driver, schema: "o'ther")
        #expect(driver.queries.last?.contains("n.nspname = 'o''ther'") == true)
        #expect(driver.queries.last?.contains("c.relname = 'orders'") == true)
        _ = try await Self.plan([.deleteIndex(Self.index("ix_ref"))], on: driver, schema: nil)
        #expect(driver.queries.last?.contains("n.nspname = 'sales'") == true)
    }
}
