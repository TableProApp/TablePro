//
//  ClickHouseColumnKindTests.swift
//  ClickHouseDriverTests
//

import Foundation
import TableProPluginKit
import Testing

struct ClickHouseColumnKindTests {
    private static let catalog = """
        name\ttype\tdefault_kind\tdefault_expression\tcomment
        String\tString\tString\tString\tString
        a\tString\t\t\t
        d\tString\tDEFAULT\tupper(a)\t
        m\tString\tMATERIALIZED\tupper(a)\t
        l\tUInt64\tALIAS\tlength(a)\t
        e\tString\tEPHEMERAL\tdefaultValueOfTypeName(\\'String\\')\traw

        """

    private let driver = ClickHousePluginDriver(config: DriverConnectionConfig(
        host: "localhost", port: 8_123, username: "default", password: "", database: "default"
    ))

    private func column(
        _ name: String,
        _ dataType: String = "String",
        kind: GenerationKind? = nil,
        expression: String? = nil,
        defaultValue: String? = nil,
        comment: String? = nil
    ) -> PluginColumnDefinition {
        PluginColumnDefinition(
            name: name, dataType: dataType, isNullable: false, defaultValue: defaultValue, comment: comment,
            generationExpression: expression, generationKind: kind
        )
    }

    private func modify(_ old: PluginColumnDefinition, _ new: PluginColumnDefinition) -> [String]? {
        driver.generateModifyColumnStatements(table: "events", schema: nil, oldColumn: old, newColumn: new)
    }

    @Test("A column read from the server says how it gets its value")
    func readsTheKind() async throws {
        let server = ClickHouseStubServer { request in
            request.body.contains("FROM system.columns")
                ? ClickHouseStubReply(statusCode: 200, body: Self.catalog)
                : ClickHouseStubReply(statusCode: 200, body: "primary_key\tsorting_key\nString\tString\na\ta\n")
        }
        let columns = try await server.connectedDriver().fetchColumns(table: "events", schema: "vb")

        #expect(columns.map { $0.name } == ["a", "d", "m", "l", "e"])
        #expect(columns.map { $0.generationKind } == [nil, nil, .stored, .virtual, .ephemeral])
        #expect(columns.map { $0.generationExpression } == [
            nil, nil, "upper(a)", "length(a)", "defaultValueOfTypeName('String')",
        ])
        #expect(columns.map { $0.defaultValue } == [nil, "upper(a)", nil, nil, nil])
        #expect(columns.map { $0.isGenerated } == [false, false, true, true, false])
    }

    @Test("A created table keeps each column's kind and expression")
    func createTable() {
        let sql = driver.generateCreateTableSQL(definition: PluginCreateTableDefinition(
            tableName: "events",
            columns: [
                column("a"),
                column("d", defaultValue: "upper(a)"),
                column("m", kind: .stored, expression: "upper(a)", comment: "c"),
                column("l", "UInt64", kind: .virtual, expression: "length(a)"),
                column("e", kind: .ephemeral, expression: "'x'"),
                column("f", kind: .ephemeral),
            ]
        ))
        #expect(sql == """
            CREATE TABLE `events` (
              `a` String,
              `d` String DEFAULT upper(a),
              `m` String MATERIALIZED upper(a) COMMENT 'c',
              `l` UInt64 ALIAS length(a),
              `e` String EPHEMERAL 'x',
              `f` String EPHEMERAL
            )
            ENGINE = MergeTree()
            ORDER BY tuple();
            """)
    }

    @Test("An added column keeps its kind and expression")
    func addColumn() {
        #expect(driver.generateAddColumnSQL(table: "events", column: column("m", kind: .stored, expression: "upper(a)"))
            == "ALTER TABLE `events` ADD COLUMN `m` String MATERIALIZED upper(a)")
    }

    @Test("A column that changes kind is given the new one, not only relieved of its default")
    func changesKind() {
        let plain = column("m")
        let defaulted = column("m", defaultValue: "'x'")
        let materialized = column("m", kind: .stored, expression: "upper(a)")
        let alias = column("m", kind: .virtual, expression: "upper(a)")

        #expect(modify(defaulted, materialized) == ["ALTER TABLE `events` MODIFY COLUMN `m` String MATERIALIZED upper(a)"])
        #expect(modify(plain, alias) == ["ALTER TABLE `events` MODIFY COLUMN `m` String ALIAS upper(a)"])
        #expect(modify(materialized, alias) == ["ALTER TABLE `events` MODIFY COLUMN `m` String ALIAS upper(a)"])
        #expect(modify(alias, defaulted) == ["ALTER TABLE `events` MODIFY COLUMN `m` String DEFAULT 'x'"])
        #expect(modify(
            materialized, column("m", kind: .stored, expression: "lower(a)")
        ) == ["ALTER TABLE `events` MODIFY COLUMN `m` String MATERIALIZED lower(a)"])
    }

    /// ClickHouse has `REMOVE MATERIALIZED` and `REMOVE ALIAS`, and none for `EPHEMERAL`.
    @Test("A column that stops being computed becomes an ordinary one")
    func becomesOrdinary() {
        let plain = column("m")
        #expect(modify(column("m", kind: .stored, expression: "upper(a)"), plain)
            == ["ALTER TABLE `events` MODIFY COLUMN `m` REMOVE MATERIALIZED"])
        #expect(modify(column("m", kind: .virtual, expression: "upper(a)"), plain)
            == ["ALTER TABLE `events` MODIFY COLUMN `m` REMOVE ALIAS"])
        #expect(modify(column("m", kind: .ephemeral, expression: "'x'"), plain) == [
            "ALTER TABLE `events` MODIFY COLUMN `m` String DEFAULT defaultValueOfTypeName('String')",
            "ALTER TABLE `events` MODIFY COLUMN `m` REMOVE DEFAULT",
        ])
    }

    /// The server keeps the kind and expression of a `MODIFY COLUMN` that names neither, and its catalog hides a secret
    /// in the expression, so restating it would overwrite the secret.
    @Test("An edit that leaves the expression alone does not restate it")
    func unchangedExpression() {
        let secret = "encrypt('aes-256-ofb', a, '[HIDDEN]')"
        #expect(modify(
            column("m", kind: .stored, expression: secret), column("m", kind: .stored, expression: secret, comment: "c")
        ) == ["ALTER TABLE `events` MODIFY COLUMN `m` String COMMENT 'c'"])
        #expect(modify(
            column("m", defaultValue: secret), column("m", defaultValue: secret, comment: "c")
        ) == ["ALTER TABLE `events` MODIFY COLUMN `m` String COMMENT 'c'"])
    }

    @Test("An expression the server hid a secret in is not written anywhere else")
    func hiddenSecret() {
        let secret = column("m", kind: .stored, expression: "encrypt('aes-256-ofb', a, '[HIDDEN]')")
        #expect(driver.schemaOperationRefusal(.addColumn(secret))?.contains("m") == true)
        #expect(driver.schemaOperationRefusal(.modifyColumn(old: column("m"), new: secret)) != nil)
        #expect(driver.schemaOperationRefusal(.modifyColumn(old: secret, new: secret)) == nil)
        #expect(driver.schemaOperationRefusal(.addColumn(column("m", kind: .stored, expression: "upper(a)"))) == nil)
    }

    @Test("A computed column is not given a default as well, but can be turned into one with a default")
    func defaultOnComputedColumn() async throws {
        let server = ClickHouseStubServer()
        let driver = server.connectedDriver()
        let computed = column("m", kind: .stored, expression: "upper(a)")
        let both = column("m", kind: .stored, expression: "upper(a)", defaultValue: "'x'")

        let refused = try await driver.reviewSchemaChange(
            table: "events", schema: nil, operations: [.modifyColumn(old: computed, new: both)]
        )
        #expect(refused.refusal?.contains("MATERIALIZED") == true)
        #expect(driver.schemaOperationRefusal(.addColumn(both))?.contains("MATERIALIZED") == true)

        let turned = try await driver.reviewSchemaChange(
            table: "events", schema: nil, operations: [.modifyColumn(old: computed, new: column("m", defaultValue: "'x'"))]
        )
        #expect(turned.refusal == nil)
        #expect(server.requests.isEmpty)
    }
}
