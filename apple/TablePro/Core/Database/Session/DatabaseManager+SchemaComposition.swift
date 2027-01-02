//
//  DatabaseManager+SchemaComposition.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

extension DatabaseManager {
    func withSchemaComposer<T: Sendable>(
        scope: DatabaseScope,
        route: ScopedDriverRoute,
        _ body: @Sendable @escaping (DatabaseDriver, any PluginDatabaseDriver) async throws -> T
    ) async throws -> T {
        try await withScopedDriver(scope: scope, route: route, cancellation: .untracked) { driver in
            guard let pluginDriver = driver.plugin else {
                throw DatabaseError.unsupportedOperation
            }
            return try await body(driver, pluginDriver)
        }
    }

    /// Composes a Structure save for Review Changes and for Save. The per-operation refusals run first
    /// and cost nothing; the driver's save-level review follows, reading the server where the
    /// engine needs it, and can refuse the save or put statements ahead of it.
    func schemaChangeStatements(
        tableName: String,
        objectKind: TableInfo.TableType,
        changes: [SchemaChange],
        scope: DatabaseScope
    ) async throws -> SchemaChangeScript {
        try await withSchemaComposer(scope: scope, route: schemaChangeRoute(for: scope)) { driver, pluginDriver in
            let constraintName = await PrimaryKeyConstraintLookup.constraintName(
                tableName: tableName,
                changes: changes,
                driver: driver
            )
            let generator = SchemaStatementGenerator(
                tableName: tableName,
                schema: scope.schema,
                objectType: objectKind,
                primaryKeyConstraintName: constraintName,
                pluginDriver: pluginDriver
            )
            let statements = try generator.generate(changes: changes)
            let operations = generator.orderedOperations(for: changes)
            let review = try await driver.reviewSchemaChange(
                table: tableName,
                schema: scope.schema,
                operations: operations
            )
            if let refusal = review.refusal {
                throw SchemaOperationRefusedError(reason: refusal)
            }
            let leading = review.leadingStatements.map { sql in
                SchemaStatement(
                    sql: sql.hasSuffix(";") ? sql : sql + ";",
                    description: "Prepare '\(tableName)'",
                    isDestructive: false
                )
            }
            return SchemaChangeScript(
                tableName: tableName,
                statements: leading + statements,
                operations: operations,
                review: review,
                warning: SchemaChangeScript.warning(for: changes, databaseType: driver.connection.type)
            )
        }
    }

    func createTableStatements(
        plan: CreateTablePlan,
        scope: DatabaseScope
    ) async throws -> CreateTableStatements {
        guard plan.definition != nil else {
            return CreateTableStatements(statements: [], issues: plan.issues, tableName: nil)
        }
        let schema = scope.schema
        return try await withSchemaComposer(scope: scope, route: schemaChangeRoute(for: scope)) { _, pluginDriver in
            await MainActor.run {
                CreateTableStatementComposer.compose(plan: plan, driver: pluginDriver, schema: schema)
            }
        }
    }

    func createTableStatements(
        definition: PluginCreateTableDefinition,
        scope: DatabaseScope,
        route: ScopedDriverRoute
    ) async throws -> [String] {
        let schema = scope.schema
        return try await withSchemaComposer(scope: scope, route: route) { _, pluginDriver in
            (pluginDriver.generateCreateTableStatements(definition: definition, schema: schema) ?? [])
                .map { StatementBlank.trimming($0) }
                .filter { !$0.isEmpty }
        }
    }
}
