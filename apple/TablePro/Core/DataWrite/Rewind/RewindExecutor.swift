//
//  RewindExecutor.swift
//  TablePro
//
//  Plans a rewind, then applies it, on the same terms as any other write.
//
//  A rewind is not a privileged operation. It goes through the execution gate, so Safe Mode and a
//  read-only connection govern it exactly as they govern a save; it takes the same scoped driver
//  lease; and it lands in query history. It is also itself recorded, so undoing an undo is an
//  ordinary rewind rather than a special case.
//

import Foundation
import os
import TableProPluginKit

struct RewindApplyResult: Sendable {
    let restoredRows: Int
    let skippedRows: Int
    let statementCount: Int
}

@MainActor
struct RewindExecutor {
    private static let logger = Logger(subsystem: "com.TablePro", category: "RewindExecutor")

    let connection: DatabaseConnection
    let scope: DatabaseScope
    let gate: any ExecutionGate

    func plan(
        for record: RewindRecord,
        factory: RowChangeStatementFactory,
        browseBuilder: (any PluginDatabaseDriver)?
    ) async throws -> RewindPlan {
        let planner = RewindPlanner(
            record: record,
            factory: factory,
            queryBuilder: Self.queryBuilder(for: connection.type, scope: scope, browseBuilder: browseBuilder)
        )
        let queries = planner.readQueries()
        let route = DatabaseManager.shared.executionRoute(for: scope)
        let recordedColumns = record.operations.first?.columns ?? []
        let recordedTypes = Array((record.columnTypeNames ?? [:]).values)
        let matchingByName = PluginManager.shared.supportsFieldRemoval(for: connection.type)
        /// Untracked: nothing offers a Stop for a rewind plan, so registering it only exposed the
        /// read to whatever else on the connection was being cancelled.
        let currentRows = try await DatabaseManager.shared.withScopedDriver(
            scope: scope,
            route: route,
            cancellation: .untracked
        ) { driver in
            var rows: [RewindCurrentRow] = []
            for query in queries {
                rows.append(contentsOf: RewindCurrentRow.rows(
                    of: try await MySQLServerValues.execute(query: query, typeNames: recordedTypes, on: driver),
                    alignedTo: recordedColumns,
                    matchingByName: matchingByName
                ))
            }
            return rows
        }
        return try planner.plan(currentRows: currentRows)
    }

    private static func queryBuilder(
        for databaseType: DatabaseType,
        scope: DatabaseScope,
        browseBuilder: (any PluginDatabaseDriver)?
    ) -> TableQueryBuilder {
        let dialect = PluginManager.shared.sqlDialect(for: databaseType)
        return TableQueryBuilder(
            databaseType: databaseType,
            pluginDriver: browseBuilder,
            dialect: dialect,
            pagination: PluginManager.shared.paginationCapability(for: databaseType),
            dialectQuote: dialect.map { quoteIdentifierFromDialect($0, databaseType: databaseType) } ?? { SQLEscaping.quoteIdentifier($0) },
            sessionDriver: DatabaseManager.shared.sessionDriver(holding: scope)
        )
    }

    static func valueTypeReads(
        for operations: [RowWriteOperation],
        columnTypeNames: [String: String],
        databaseType: DatabaseType,
        scope: DatabaseScope
    ) -> ValueTypeReads? {
        guard AppSettingsManager.shared.history.keepRewindHistory,
              let driver = DatabaseManager.shared.driver(for: scope.connectionId) else { return nil }
        return ValueTypeReads(
            operations: operations,
            columnTypeNames: columnTypeNames,
            databaseType: databaseType,
            queryBuilder: queryBuilder(for: databaseType, scope: scope, browseBuilder: nil),
            expression: driver.valueTypeExpression
        )
    }

    /// A restore is an ordinary write, so it goes into query history like one.
    private func recordHistory(for plan: RewindPlan, results: [DataWriteStepResult]) {
        for (statement, result) in zip(plan.historyStatements, results) {
            let sql = statement.trimmingCharacters(in: .whitespacesAndNewlines)
            let request = QueryHistoryRecordRequest(
                query: sql.hasSuffix(";") ? sql : sql + ";",
                connectionId: connection.id,
                databaseName: scope.database,
                databaseType: connection.type,
                schemaName: scope.schema,
                source: .rowEdit,
                executionTime: result.executionTime,
                rowCount: result.rowsAffected,
                wasSuccessful: true
            )
            Task(priority: .utility) { await QueryHistoryManager.shared.record(request) }
        }
    }

    /// `SET IDENTITY_INSERT` runs outside the transaction, so it is not a step and would otherwise be missing from the
    /// record of a restore that depended on it.
    private func recordSideStatementHistory(_ statements: [String]) {
        for statement in statements {
            let sql = statement.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !sql.isEmpty else { continue }
            let request = QueryHistoryRecordRequest(
                query: sql.hasSuffix(";") ? sql : sql + ";",
                connectionId: connection.id,
                databaseName: scope.database,
                databaseType: connection.type,
                schemaName: scope.schema,
                source: .rowEdit,
                executionTime: 0,
                rowCount: -1,
                wasSuccessful: true
            )
            Task(priority: .utility) { await QueryHistoryManager.shared.record(request) }
        }
    }

    /// Keeps the restore itself restorable, by storing it as the save it is: the rows it touched,
    /// with the images the other way round. Undoing an undo is then the same operation again
    /// rather than a special case.
    private func captureInverseRecord(for plan: RewindPlan, operations: [RowWriteOperation]) async {
        guard AppSettingsManager.shared.history.keepRewindHistory else { return }
        guard !operations.isEmpty else { return }

        await QueryHistoryManager.shared.recordRewindSnapshot(
            RewindRecord(
                id: UUID(),
                historyId: nil,
                connectionId: connection.id,
                databaseType: connection.type,
                target: plan.record.target,
                capturedAt: Date(),
                generatedColumns: plan.record.generatedColumns,
                identityColumns: plan.record.identityColumns,
                columnTypeNames: plan.record.columnTypeNames,
                operations: operations,
                writtenThroughView: plan.record.writtenThroughView,
                viewBaseTable: plan.record.viewBaseTable
            )
        )
    }

    // In the order the restore ran them, each step ordered by when the restore ran it, since undoing the restore
    // runs its record backwards.
    static func inverseOperations(of plan: RewindPlan) -> [RowWriteOperation] {
        let restored = plan.rows.filter { $0.outcome.restores }.map(\.operation)
        var rank: [RewindPlanner.RunEntry: Int] = [:]
        for (position, entry) in RewindPlanner.runOrder(of: restored).enumerated() {
            rank[entry] = position
        }
        return restored.enumerated().reversed().map { index, source -> RowWriteOperation in
            let kind = source.kind.inverted
            // The same stored refusal a save through a view writes, so a build without the view flag refuses too.
            let throughView = plan.record.writtenThroughView == true && kind == .delete
            let steps = source.steps.map { sourceSteps in
                sourceSteps.indices.reversed().map { stepIndex in
                    sourceSteps[stepIndex].inverted.reordered(rank[.init(operation: index, step: stepIndex)] ?? 0)
                }
            }
            return RowWriteOperation(
                kind: kind,
                target: source.target,
                columns: source.columns,
                primaryKeyColumns: source.primaryKeyColumns,
                preImage: source.postImage,
                postImage: source.preImage,
                writtenColumns: source.writtenColumns,
                refusal: throughView ? .identityNotPreservable : nil,
                preImageAbsentColumns: source.postImageAbsentColumns,
                postImageAbsentColumns: source.preImageAbsentColumns,
                rowLocator: source.rowLocator,
                order: steps?.first?.order ?? rank[.init(operation: index, step: nil)],
                steps: steps
            )
        }
    }

    func apply(_ plan: RewindPlan) async throws -> RewindApplyResult {
        let displaySQL = plan.displayStatements.joined(separator: "\n")

        var writePlan = DataWritePlan(
            scope: scope,
            databaseType: connection.type,
            steps: zip(plan.statements, plan.lookups).map { statement, lookup in
                DataWriteStep(
                    kind: .rowWrite,
                    statement: statement,
                    expectedRowCount: 1,
                    tableName: plan.record.target.table,
                    lookup: lookup
                )
            },
            prologue: plan.prologue,
            epilogue: plan.epilogue,
            prologueIsRequired: true
        )
        let inverse = Self.inverseOperations(of: plan)
        writePlan.valueTypeReads = Self.valueTypeReads(
            for: inverse,
            columnTypeNames: plan.record.columnTypeNames ?? [:],
            databaseType: connection.type,
            scope: scope
        )
        let savedPlan = writePlan

        let route = DatabaseManager.shared.executionRoute(for: scope)
        let commitMode = DatabaseManager.shared.commitMode(for: connection.id)
        let run = try await gate.authorizing(
            OperationRequest(
                connectionId: connection.id,
                databaseType: connection.type,
                sql: displaySQL,
                kind: .writeQuery,
                caller: .userInterface,
                capabilities: .interactiveUser,
                operationDescription: String(localized: "Restore Previous Values")
            )
        ) {
            try await DatabaseManager.shared.withScopedDriver(
                scope: scope,
                route: route,
                cancellation: .protectedWrite
            ) { driver in
                try await DataWriteExecutor.run(savedPlan, commitMode: commitMode, on: driver)
            }
        }

        recordHistory(for: plan, results: run.results)
        recordSideStatementHistory(run.sideStatements)
        await captureInverseRecord(for: plan, operations: inverse.recording(valueTypes: run.valueTypes))

        Self.logger.info(
            "Restored \(plan.restorableCount, privacy: .public) rows in \(run.results.count, privacy: .public) statements"
        )
        return RewindApplyResult(
            restoredRows: plan.restorableCount,
            skippedRows: plan.skippedCount,
            statementCount: run.results.count
        )
    }
}
