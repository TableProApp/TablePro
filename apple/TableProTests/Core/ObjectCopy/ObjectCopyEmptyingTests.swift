//
//  ObjectCopyEmptyingTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private final class EmptyingDriver: PluginDriverStub, @unchecked Sendable {
    // Each table, and the tables its keys point at.
    private let keys: [String: [String]]
    private let hasNullableKeys: Bool
    private let checksKeys: Bool
    let supportsTransactions: Bool

    init(keys: [String: [String]], hasNullableKeys: Bool = true, checksKeys: Bool = true, supportsTransactions: Bool = true) {
        self.keys = keys
        self.hasNullableKeys = hasNullableKeys
        self.checksKeys = checksKeys
        self.supportsTransactions = supportsTransactions
    }

    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        (keys[table] ?? []).map {
            PluginForeignKeyInfo(
                name: "fk_\(table)_\($0)", column: "\($0)_id", referencedTable: $0, referencedColumn: "id",
                referencedDatabase: nil, referencedSchema: "shop"
            )
        }
    }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        var found: [String: [PluginForeignKeyInfo]] = [:]
        for table in keys.keys { found[table] = try await fetchForeignKeys(table: table, schema: schema) }
        return found
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        [PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true)]
            + (keys[table] ?? []).map { PluginColumnInfo(name: "\($0)_id", dataType: "int", isNullable: hasNullableKeys) }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(
            columns: ["v"], columnTypeNames: ["INT"], rows: [[.text(checksKeys ? "1" : "0")]], rowsAffected: 0, executionTime: 0
        )
    }
}

@MainActor
struct ObjectCopyEmptyingTests {
    private func step(
        _ name: String, empties: Bool = true, creates: Bool = false, keyChecks: [ObjectCopyKeyCheck]? = []
    ) -> ObjectCopyTableStep {
        ObjectCopyTableStep(
            selection: ObjectCopySelection(kind: .table, name: name, schema: nil),
            dropStatements: [],
            sequenceStatements: [],
            createStatements: creates ? [SyncStatement(sql: "CREATE TABLE \(name)", objectName: name, summary: "create")] : [],
            truncateStatements: empties ? [SyncStatement(sql: "DELETE FROM \(name)", objectName: name, summary: "empty")] : [],
            columns: ["id"],
            primaryKeyColumns: ["id"],
            sourceQuery: "SELECT id FROM \(name)",
            targetTable: name,
            targetSchema: nil,
            estimatedRows: nil,
            copiesData: true,
            copiesIdentityColumn: false,
            note: nil,
            keyChecks: keyChecks
        )
    }

    private func emptying(_ steps: [ObjectCopyTableStep], on driver: EmptyingDriver) async -> ObjectCopyEmptying? {
        let adapter = PluginDriverAdapter(connection: DatabaseConnection(name: "Test", type: .mysql), pluginDriver: driver)
        return await ObjectCopyPlanner.emptying(of: steps, schema: nil, database: "shop", on: adapter)
    }

    @Test("A table that points at itself has its key cleared, and its keys counted")
    func selfReference() async throws {
        let staff = step("staff")
        let found = try #require(await emptying([staff], on: EmptyingDriver(keys: ["staff": ["staff"]])))

        #expect(found.unlinks.flatMap(\.statements).map(\.sql) == [
            "UPDATE `staff` SET `staff_id` = NULL WHERE `staff_id` IS NOT NULL",
        ])
        #expect(found.deletes == [staff.id])
        #expect(found.keyChecks.map(\.check.constraint) == ["fk_staff_staff"])
    }

    @Test("Tables that point at each other have one key between them cleared, and that one's table emptied last")
    func circle() async throws {
        let labels = step("labels")
        let staff = step("staff")
        let found = try #require(await emptying(
            [labels, staff], on: EmptyingDriver(keys: ["labels": ["staff"], "staff": ["labels"]])
        ))

        #expect(found.unlinks.map(\.selection.name) == ["labels"])
        #expect(found.deletes == [staff.id, labels.id])
        #expect(Set(found.keyChecks.map(\.table)) == ["labels", "staff"])
    }

    @Test("A key that takes no NULL is left alone, and the server says why it refuses the delete")
    func requiredKey() async throws {
        let found = try #require(await emptying(
            [step("staff")], on: EmptyingDriver(keys: ["staff": ["staff"]], hasNullableKeys: false)
        ))

        #expect(found.unlinks.isEmpty)
    }

    @Test("Tables whose keys form no circle, a session that checks none and a server with no transactions need nothing")
    func nothingToClear() async {
        let own = ["staff": ["staff"]]

        let ordered = await emptying([step("album"), step("artist")], on: EmptyingDriver(keys: ["album": ["artist"]]))
        #expect(ordered?.deletes == nil)
        let unchecked = await emptying([step("staff")], on: EmptyingDriver(keys: own, checksKeys: false))
        #expect(unchecked?.deletes == nil)
        let untransacted = await emptying([step("staff")], on: EmptyingDriver(keys: own, supportsTransactions: false))
        #expect(untransacted?.deletes == nil)
    }

    @Test("The checks stay on when a key of a table created beside the emptied one cannot be counted")
    func uncountableKeyKeepsTheChecks() async throws {
        let created = ObjectCopyKeyCheck(constraint: "fk_new", sql: "SELECT COUNT(*) FROM badge")
        let driver = EmptyingDriver(keys: ["staff": ["staff"]])

        let counted = try #require(await emptying(
            [step("staff"), step("badge", empties: false, creates: true, keyChecks: [created])], on: driver
        ))
        #expect(counted.keyChecks.map(\.check.constraint) == ["fk_staff_staff", "fk_new"])

        let uncounted = try #require(await emptying(
            [step("staff"), step("badge", empties: false, creates: true, keyChecks: nil)], on: driver
        ))
        #expect(uncounted.keyChecks.isEmpty)
        #expect(!uncounted.unlinks.isEmpty)
    }
}
