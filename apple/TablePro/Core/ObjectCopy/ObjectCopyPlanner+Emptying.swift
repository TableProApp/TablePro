//
//  ObjectCopyPlanner+Emptying.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

extension ObjectCopyPlanner {
    // DELETE where the run promises a rollback: TRUNCATE commits implicitly where DDL is not transactional.
    nonisolated static func emptyStatements(
        table: String,
        schema: String?,
        prefersDelete: Bool,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType
    ) throws -> [SyncStatement] {
        let qualified = SchemaQualifiedName.render(
            name: table, schema: schema, databaseType: databaseType, quote: driver.quoteIdentifier
        )
        let truncate = prefersDelete
            ? nil
            : driver.truncateTableStatements(table: table, schema: schema, cascade: false)?.first
        let sql = truncate ?? driver.rowDeleteStatement(table: qualified, predicate: nil) ?? "DELETE FROM \(qualified)"
        let summary = String(format: String(localized: "Empty %@ before copying"), table)
        let hazards = [SyncHazard(
            kind: .dataLoss,
            severity: .refusedByDefault,
            explanation: String(
                format: String(localized: "Every row already in %@ is removed."), table
            )
        )]
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        guard let statements = SQLScriptText(databaseType: databaseType, grammar: grammar)
            .sendableStatements(ofForeignText: sql)
        else { throw CompareSyncError.severalStatements(in: table) }
        return statements.map { statement in
            SyncStatement(sql: statement, objectName: table, summary: summary, hazards: hazards)
        }
    }

    // Emptied tables that point at themselves or at each other in a circle, which the server can refuse to empty and to
    // fill again while it checks their keys.
    // Nil where no emptied table is one of those, and the clears run as they are.
    internal static func emptying(
        of steps: [ObjectCopyTableStep],
        schema: String?,
        database: String?,
        on driver: DatabaseDriver
    ) async -> ObjectCopyEmptying? {
        guard let plugin = driver.plugin, plugin.supportsTransactions else { return nil }
        let emptied = steps.filter { $0.isEmptied }
        let order = await ForeignKeyWriteOrder.read(
            tables: emptied.map(\.targetTable), schema: schema, database: database, on: driver
        )
        guard order.groups.contains(where: { !$0.circular.isEmpty || !$0.selfReferencing.isEmpty }),
              await ForeignKeyEnforcement.isOn(driver) else { return nil }

        var unlinks: [ObjectCopyStatementGroup] = []
        var deletes: [String] = []
        for group in order.groups.reversed() {
            let emptying = await order.emptying(group, only: Set(group.members), schema: schema, on: driver)
            unlinks += emptying.unlinks.compactMap { unlink in
                let step = emptied[unlink.member]
                return clearKeysStatement(
                    unlink.columns, of: step, driver: plugin, databaseType: driver.connection.type
                ).map { ObjectCopyStatementGroup(step.selection, [$0]) }
            }
            deletes += emptying.deletes.map { emptied[$0].id }
        }
        return ObjectCopyEmptying(
            unlinks: unlinks,
            deletes: deletes,
            keyChecks: await fillChecks(of: steps, in: order, schema: schema, on: driver)
        )
    }

    nonisolated private static func clearKeysStatement(
        _ columns: [String],
        of step: ObjectCopyTableStep,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType
    ) -> SyncStatement? {
        let statements = SQLImportStatements(
            databaseTypeId: databaseType.rawValue,
            qualifiedTableName: SchemaQualifiedName.render(
                name: step.targetTable, schema: step.targetSchema, databaseType: databaseType, quote: driver.quoteIdentifier
            ),
            parameterStyle: driver.parameterStyle,
            quoteIdentifier: driver.quoteIdentifier,
            rowUpdateStatement: driver.rowUpdateStatement
        )
        return statements.clearColumnsStatement(columns).map {
            SyncStatement(
                sql: $0,
                objectName: step.targetTable,
                summary: String(format: String(localized: "Empty %@ before copying"), step.targetTable)
            )
        }
    }

    // The checks go off for every row of the run, so the keys of every table it fills are counted. Empty where one
    // cannot be, and then the checks stay on.
    private static func fillChecks(
        of steps: [ObjectCopyTableStep],
        in order: ForeignKeyWriteOrder,
        schema: String?,
        on driver: DatabaseDriver
    ) async -> [ForeignKeyCheck] {
        var checks = await order.keyChecks(for: Array(order.tables.indices), schema: schema, on: driver)
        guard !checks.isEmpty else { return [] }
        for step in steps where step.copiesData && !step.isEmptied {
            guard !step.createStatements.isEmpty, let created = step.keyChecks else { return [] }
            checks += created.map { ForeignKeyCheck(table: step.targetTable, check: $0) }
        }
        return checks
    }
}
