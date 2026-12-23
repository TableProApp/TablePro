//
//  ClickHouseModifyColumnTests.swift
//  ClickHouseDriverTests
//

import Foundation
import TableProPluginKit
import Testing

struct ClickHouseModifyColumnTests {
    private let driver = ClickHousePluginDriver(config: DriverConnectionConfig(
        host: "localhost", port: 8_123, username: "default", password: "", database: "default"
    ))

    private func modify(_ old: PluginColumnDefinition, _ new: PluginColumnDefinition) -> [String]? {
        driver.generateModifyColumnStatements(table: "events", schema: nil, oldColumn: old, newColumn: new)
    }

    /// The HTTP interface answers two statements in one request with "Multi-statements are not allowed".
    @Test("A rename and the changes made with it are statements of their own")
    func renameWithOtherChanges() {
        let old = PluginColumnDefinition(name: "a", dataType: "Int32", isNullable: false)
        let new = PluginColumnDefinition(name: "b", dataType: "Int64", isNullable: false, comment: "c")
        #expect(modify(old, new) == [
            "ALTER TABLE `events` RENAME COLUMN `a` TO `b`",
            "ALTER TABLE `events` MODIFY COLUMN `b` Int64 COMMENT 'c'",
        ])
    }

    @Test("A column that stops allowing NULL loses the Nullable around its type")
    func disallowNull() {
        let old = PluginColumnDefinition(name: "a", dataType: "Nullable(String)", isNullable: true)
        let new = PluginColumnDefinition(name: "a", dataType: "Nullable(String)", isNullable: false)
        #expect(modify(old, new) == ["ALTER TABLE `events` MODIFY COLUMN `a` String"])
        #expect(modify(new, old) == ["ALTER TABLE `events` MODIFY COLUMN `a` Nullable(String)"])
    }

    @Test("A type that allows NULL on a column that refuses it is not guessed at")
    func contradictingNullability() async throws {
        let server = ClickHouseStubServer()
        let driver = server.connectedDriver()
        let old = PluginColumnDefinition(name: "a", dataType: "String", isNullable: false)
        for isNullable in [false, true] {
            let new = PluginColumnDefinition(name: "a", dataType: "Nullable(String)", isNullable: isNullable)
            let review = try await driver.reviewSchemaChange(
                table: "events", schema: nil, operations: [.modifyColumn(old: old, new: new)]
            )
            #expect((review.refusal == nil) == isNullable)
        }
    }

    @Test("A cleared default and a cleared comment are removed, not left out")
    func clearedDefaultAndComment() {
        let old = PluginColumnDefinition(name: "a", dataType: "Int32", isNullable: false, defaultValue: "1", comment: "c")
        let new = PluginColumnDefinition(name: "a", dataType: "Int32", isNullable: false)
        #expect(modify(old, new) == [
            "ALTER TABLE `events` MODIFY COLUMN `a` REMOVE DEFAULT",
            "ALTER TABLE `events` MODIFY COLUMN `a` REMOVE COMMENT",
        ])
        #expect(modify(new, new) == nil)
    }

    /// The kind is read for the table being saved. It was kept from the last table read, whichever that was.
    @Test("A computed column is not given a default, renamed or not")
    func computedColumn() async throws {
        let server = ClickHouseStubServer { _ in
            ClickHouseStubReply(statusCode: 200, body: "name\tdefault_kind\nString\tString\na\tMATERIALIZED\n")
        }
        let driver = server.connectedDriver()
        let old = PluginColumnDefinition(name: "a", dataType: "Int32", isNullable: false)
        let other = PluginColumnDefinition(name: "z", dataType: "Int32", isNullable: false)
        let given = PluginColumnDefinition(name: "b", dataType: "Int32", isNullable: false, defaultValue: "1")

        let refused = try await driver.reviewSchemaChange(
            table: "events", schema: "vb", operations: [.modifyColumn(old: old, new: given)]
        )
        #expect(refused.refusal?.contains("MATERIALIZED") == true)
        #expect(server.requests.last?.body.contains("database = 'vb' AND table = 'events'") == true)

        let allowed = try await driver.reviewSchemaChange(
            table: "events", schema: "vb", operations: [.modifyColumn(old: other, new: given)]
        )
        #expect(allowed.refusal == nil)

        let asked = server.requests.count
        _ = try await driver.reviewSchemaChange(
            table: "events", schema: "vb", operations: [.modifyColumn(old: old, new: other)]
        )
        #expect(server.requests.count == asked, "a change with no default asks nothing")
    }
}
