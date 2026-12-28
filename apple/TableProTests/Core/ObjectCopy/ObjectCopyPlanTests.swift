//
//  ObjectCopyPlanTests.swift
//  TableProTests
//
//  What the plan promises the runner and the review pane, which is where
//  emptying a table and refilling it have to agree.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class TruncatingEngineDriver: PluginDriverStub, @unchecked Sendable {
    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }

    func rowDeleteStatement(table: String, predicate: String?) -> String? {
        predicate == nil ? "TRUNCATE TABLE \(table)" : nil
    }
}

private final class RestartingDriver: PluginDriverStub, PluginIdentityRestart, @unchecked Sendable {
    func identityRestartStatements(table: String, schema: String?, columns: [PluginColumnDefinition]) -> [String] {
        columns.map { "RESTART \(schema ?? "").\(table).\($0.name)" }
    }
}

struct ObjectCopyPlanTests {
    private func endpoint(
        _ database: String,
        schema: String? = nil,
        connectionId: UUID = UUID()
    ) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: connectionId, database: database, schema: schema),
            connectionName: "server",
            databaseType: .postgresql,
            safeModeLevel: .silent,
            color: .blue
        )
    }

    private func request(
        content: ObjectCopyContent = .data,
        existingPolicy: ObjectCopyExistingPolicy = .replace,
        errorHandling: ImportErrorHandling = .stopAndRollback,
        wrapEachTableInTransaction: Bool = true,
        destination: ObjectCopyDestination? = nil
    ) -> ObjectCopyRequest {
        ObjectCopyRequest(
            source: endpoint("app"),
            destination: destination ?? .existing(endpoint("staging")),
            objects: [],
            content: content,
            existingPolicy: existingPolicy,
            errorHandling: errorHandling,
            wrapEachTableInTransaction: wrapEachTableInTransaction
        )
    }

    private func statement(_ sql: String, _ object: String) -> SyncStatement {
        SyncStatement(sql: sql, objectName: object, summary: sql)
    }

    private func step(
        _ name: String,
        copiesData: Bool = true,
        truncates: Bool = true,
        identityRestart: [SyncStatement] = []
    ) -> ObjectCopyTableStep {
        ObjectCopyTableStep(
            selection: ObjectCopySelection(kind: .table, name: name, schema: "public"),
            dropStatements: [],
            sequenceStatements: [],
            createStatements: [],
            truncateStatements: truncates ? [statement("DELETE FROM \(name)", name)] : [],
            columns: copiesData ? ["id"] : [],
            primaryKeyColumns: ["id"],
            sourceQuery: "SELECT \"id\" FROM \"\(name)\"",
            targetTable: name,
            targetSchema: "public",
            estimatedRows: nil,
            copiesData: copiesData,
            copiesIdentityColumn: false,
            note: nil,
            identityRestartStatements: identityRestart
        )
    }

    private func plan(
        _ steps: [ObjectCopyTableStep],
        request: ObjectCopyRequest? = nil,
        schemaStatements: [SyncStatement] = [],
        emptying: ObjectCopyEmptying? = nil
    ) -> ObjectCopyPlan {
        ObjectCopyPlan(
            request: request ?? self.request(),
            createsDatabase: false,
            tableSteps: steps,
            definitionSteps: [],
            schemaStatements: schemaStatements,
            emptying: emptying
        )
    }

    /// The defect this suite exists for. A table with no writable column in common is not in
    /// `dataSteps`, so clearing it deleted every row the target had and wrote nothing back, while
    /// the review said only that the two sides shared no writable column.
    @Test
    func aTableThatCopiesNoRowsIsNeverEmptied() {
        let copied = step("orders")
        let unwritable = step("legacy_audit", copiesData: false)

        let cleared = plan([copied, unwritable]).clearGroups.map(\.selection.name)

        #expect(cleared == ["orders"])
    }

    /// Children first, so the first parent DELETE does not meet child rows a cascading key would
    /// take out of a table the user never selected.
    @Test
    func tablesAreEmptiedChildrenFirst() {
        let cleared = plan([step("customers"), step("orders")]).clearGroups.map(\.selection.name)

        #expect(cleared == ["orders", "customers"])
    }

    /// Emptying a table is reversible only while the transaction that emptied it is still open, so
    /// a run that promises a rollback cannot put its DELETEs in a phase of their own.
    @Test
    func aPromisedRollbackKeepsTheClearsInsideTheDataTransaction() {
        #expect(plan([step("orders")]).clearsInsideDataTransaction)
    }

    @Test
    func aRunThatPromisesNoRollbackClearsAhead() {
        #expect(!(plan(
            [step("orders")],
            request: request(errorHandling: .skipAndContinue)
        ).clearsInsideDataTransaction))
        /// PostgreSQL commits a transaction a failure aborted as a ROLLBACK, which keeps nothing.
        #expect(!(plan(
            [step("orders")],
            request: request(errorHandling: .stopAndCommit)
        ).clearsInsideDataTransaction))
        #expect(!(plan(
            [step("orders")],
            request: request(wrapEachTableInTransaction: false)
        ).clearsInsideDataTransaction))
    }

    /// Nothing to empty means nothing to promise, and the per-table transactions stay.
    @Test
    func aCopyWithNothingToEmptyKeepsItsPerTableTransactions() {
        #expect(!(plan([step("orders", truncates: false)]).clearsInsideDataTransaction))
    }

    /// The script is what the user approves, so it has to be in the order the run uses. Shown
    /// against each table instead, it said the parent was emptied after the child had been filled.
    @Test
    func theScriptEmptiesEveryTableBeforeItReadsAny() {
        let script = plan([step("customers"), step("orders")]).scriptText
        let lines = script.components(separatedBy: "\n").filter { !$0.isEmpty }

        guard let lastDelete = lines.lastIndex(where: { $0.hasPrefix("DELETE FROM") }),
              let firstSelect = lines.firstIndex(where: { $0.hasPrefix("SELECT") }) else {
            Issue.record("the script named neither the clears nor the reads:\n\(script)")
            return
        }
        #expect(lastDelete < firstSelect)
        /// Children first there too, or the script and the run disagree about the cascade.
        #expect(lines.filter { $0.hasPrefix("DELETE FROM") } == ["DELETE FROM orders;", "DELETE FROM customers;"])
    }

    @Test("Tables that point at each other are emptied in the order their keys allow, after the key between them is cleared")
    func aCircleIsEmptiedInItsOwnOrder() {
        let labels = step("labels")
        let staff = step("staff")
        let built = plan([staff, labels], emptying: ObjectCopyEmptying(
            unlinks: [ObjectCopyStatementGroup(labels.selection, [statement("UPDATE labels SET lead = NULL", "labels")])],
            deletes: [staff.id, labels.id],
            keyChecks: []
        ))

        #expect(built.clearGroups.map(\.selection.name) == ["staff", "labels"])
        let lines = built.scriptText.components(separatedBy: "\n")
        #expect(lines.filter { $0.hasPrefix("UPDATE") || $0.hasPrefix("DELETE") } == [
            "UPDATE labels SET lead = NULL;", "DELETE FROM staff;", "DELETE FROM labels;",
        ])
    }

    /// A new database carries only whatever schema its engine gives it, so the rest are created
    /// before the first `CREATE TABLE` names one.
    @Test
    func schemaStatementsLeadTheScriptAndTheDDL() {
        let create = statement("CREATE SCHEMA IF NOT EXISTS \"sales\"", "sales")
        let built = plan([step("orders", truncates: false)], schemaStatements: [create])

        #expect(built.ddlStatements.first?.sql == create.sql)
        #expect(built.scriptText.hasPrefix(create.sql + ";\n"))
    }

    /// What the review shows is a script for the target's own client, so an Oracle unit is followed
    /// by the `/` line SQL*Plus needs to run it, while the statement the runner sends stays bare.
    @Test
    func theScriptEndsEachStatementTheWayTheTargetsClientDoes() {
        let oracle = DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: "APP", schema: nil),
            connectionName: "server",
            databaseType: .oracle,
            safeModeLevel: .silent,
            color: .blue
        )
        let unit = "CREATE OR REPLACE PROCEDURE p IS BEGIN NULL; END;"
        let copy = ObjectCopyPlan(
            request: ObjectCopyRequest(
                source: oracle,
                destination: .existing(oracle),
                objects: [],
                content: .structure,
                existingPolicy: .replace,
                errorHandling: .stopAndRollback,
                wrapEachTableInTransaction: true
            ),
            createsDatabase: false,
            tableSteps: [],
            definitionSteps: [],
            schemaStatements: [statement("CREATE TABLE t (a NUMBER)", "t"), statement(unit, "p")]
        )

        #expect(copy.scriptText == "CREATE TABLE t (a NUMBER);\n\(unit)\n/")
        #expect(copy.ddlStatements.map(\.sql) == ["CREATE TABLE t (a NUMBER)", unit])
    }

    /// One object fails once per phase it reaches, so a table whose CREATE failed under Skip and
    /// Continue fails again in the data phase. Listed by the selection's id a SwiftUI `ForEach` saw
    /// a duplicate identifier and dropped one of the two messages.
    @Test
    func everyFailureKeepsAnIdentityOfItsOwn() {
        let selection = ObjectCopySelection(kind: .table, name: "orders", schema: "public")
        let result = ObjectCopyRunResult(
            outcomes: [
                ObjectCopyObjectOutcome(selection: selection, rowsCopied: 0, error: "syntax error"),
                ObjectCopyObjectOutcome(selection: selection, rowsCopied: 0, error: "does not exist")
            ],
            rowsCopied: 0,
            cancelled: false,
            createdDatabase: nil
        )

        let failures = result.failures
        #expect(failures.count == 2)
        #expect(Set(failures.map(\.id)).count == 2)
        #expect(failures.map(\.outcome.error) == ["syntax error", "does not exist"])
        /// The summary still counts the object once, which is the reason the ids had to collide.
        #expect(result.failedCount == 1)
    }

    @Test
    func partlyCopiedListsViewsAsWellAsTables() {
        let table = ObjectCopyTableStep(
            selection: ObjectCopySelection(kind: .table, name: "orders", schema: "public"),
            dropStatements: [],
            sequenceStatements: [],
            createStatements: [statement("CREATE TABLE orders (id int)", "orders")],
            truncateStatements: [],
            columns: [],
            primaryKeyColumns: [],
            sourceQuery: "",
            targetTable: "orders",
            targetSchema: "public",
            estimatedRows: nil,
            copiesData: false,
            copiesIdentityColumn: false,
            note: "The source and the target share no writable column."
        )
        let view = ObjectCopyDefinitionStep(
            selection: ObjectCopySelection(kind: .materializedView, name: "totals", schema: "public"),
            dropStatements: [],
            createStatements: [statement("CREATE MATERIALIZED VIEW totals AS SELECT 1", "totals")],
            note: SourceObjectIndexes.notCarriedByTargetNote
        )
        let quiet = ObjectCopyDefinitionStep(
            selection: ObjectCopySelection(kind: .view, name: "recent", schema: "public"),
            dropStatements: [],
            createStatements: [statement("CREATE VIEW recent AS SELECT 1", "recent")]
        )

        let copy = ObjectCopyPlan(
            request: request(content: .structure),
            createsDatabase: false,
            tableSteps: [table],
            definitionSteps: [view, quiet]
        )

        #expect(copy.partialNotes.map(\.selection.name) == ["orders", "totals"])
        #expect(copy.partialNotes.last?.text == SourceObjectIndexes.notCarriedByTargetNote)
    }

    @Test("Emptying a table the engine takes no bare DELETE on uses the driver's own statement")
    func emptyingUsesDriverDeleteForm() throws {
        let statements = try ObjectCopyPlanner.emptyStatements(
            table: "orders",
            schema: nil,
            prefersDelete: true,
            driver: TruncatingEngineDriver(),
            databaseType: .clickhouse
        )

        #expect(statements.map(\.sql) == ["TRUNCATE TABLE `orders`"])
        #expect(statements.allSatisfy { $0.isRefusedByDefault })
    }

    @Test("An identity moves past the copied keys once the rows are in, ahead of the triggers")
    func identityRestartRunsAfterTheRows() throws {
        let restart = statement("SELECT setval('orders_id_seq', 9)", "orders")
        let unwritten = statement("SELECT setval('lines_id_seq', 1)", "lines")
        let createTrigger = statement("CREATE TRIGGER audit AFTER INSERT ON orders EXECUTE FUNCTION log()", "audit")
        let trigger = ObjectCopyDefinitionStep(
            selection: ObjectCopySelection(kind: .trigger, name: "audit", schema: "public"),
            dropStatements: [],
            createStatements: [createTrigger]
        )
        let copy = ObjectCopyPlan(
            request: request(),
            createsDatabase: false,
            tableSteps: [
                step("orders", identityRestart: [restart]),
                step("lines", copiesData: false, identityRestart: [unwritten])
            ],
            definitionSteps: [trigger]
        )

        #expect(copy.afterDataGroups.map(\.selection.name) == ["orders", "audit"])
        #expect(copy.afterDataStatements.map(\.sql) == [restart.sql, createTrigger.sql])
        let script = copy.scriptText
        let rows = try #require(script.range(of: #"SELECT "id" FROM "orders";"#))
        let moved = try #require(script.range(of: restart.sql))
        #expect(rows.upperBound <= moved.lowerBound)
        #expect(!script.contains("lines_id_seq"))
    }

    @Test("Each restart the target's driver writes is attributed to the table it moves")
    func restartStatementsNameTheTable() {
        let statements = ObjectCopyTableDDL.identityRestart(
            table: "orders",
            schema: "public",
            columns: [PluginColumnDefinition(name: "id", dataType: "integer", autoIncrement: true)],
            driver: RestartingDriver()
        )

        #expect(statements.map(\.sql) == ["RESTART public.orders.id"])
        #expect(statements.map(\.objectName) == ["orders"])
    }
}
