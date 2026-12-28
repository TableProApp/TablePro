import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class VariantDriver: PluginDriverStub, @unchecked Sendable {
    var types: [[PluginCellValue]] = []
    var readFails = false
    private(set) var statements: [String] = []

    func execute(query: String) async throws -> PluginQueryResult {
        statements.append(query)
        guard query.hasPrefix("SELECT") else { return .empty }
        if readFails { throw DatabaseError.queryFailed("deadlock") }
        return PluginQueryResult(
            columns: ["id", "v", ""], columnTypeNames: ["int", "sql_variant", "sql_variant"], rows: types, rowsAffected: 0, executionTime: 0
        )
    }

    func quoteIdentifier(_ name: String) -> String { "[\(name)]" }

    func literal(for value: PluginCellValue, valueType: String) -> String? {
        guard let text = value.asText else { return nil }
        return valueType == "int" && Int(text) == nil ? nil : "TYPED('\(text)', \(valueType))"
    }

    func valueTypeExpression(forColumn column: String, typeName: String) -> String? {
        typeName == "sql_variant" ? "TYPE_OF([\(column)])" : nil
    }
}

@MainActor
struct ValueTypeReadsTests {
    private static let typeNames = ["id": "int", "name": "nvarchar", "v": "sql_variant"]
    private let target = DataWriteTarget(database: "shop", schema: "dbo", table: "settings")

    private func operation(
        _ kind: RowWriteKind,
        from preImage: [PluginCellValue]?,
        to postImage: [PluginCellValue]?,
        writing columns: [String]? = nil
    ) -> RowWriteOperation {
        RowWriteOperation(
            kind: kind, target: target, columns: ["id", "name", "v"], primaryKeyColumns: ["id"],
            preImage: preImage, postImage: postImage, writtenColumns: columns ?? ["id", "name", "v"], refusal: nil
        )
    }

    private func reads(_ operations: [RowWriteOperation], on driver: VariantDriver) -> ValueTypeReads? {
        let dialect = PluginMetadataRegistry.shared.snapshot(for: .mssql)?.editor.sqlDialect
        return ValueTypeReads(
            operations: operations,
            columnTypeNames: Self.typeNames,
            databaseType: .mssql,
            queryBuilder: TableQueryBuilder(
                databaseType: .mssql, dialect: dialect, pagination: .offset, dialectQuote: { "[\($0)]" }
            ),
            expression: driver.valueTypeExpression
        )
    }

    private func adapter(_ driver: VariantDriver) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: driver)
    }

    @Test("Only the old values a restore writes back are read, by key")
    func readsWhatARestoreNeeds() throws {
        let driver = VariantDriver()
        let read = try #require(reads([
            operation(.update, from: ["1", "a", "10"], to: ["1", "b", "10"], writing: ["name"]),
            operation(.update, from: ["2", "a", "20"], to: ["2", "a", "x"], writing: ["v"]),
            operation(.update, from: ["3", "a", .null], to: ["3", "a", "x"], writing: ["v"]),
            operation(.delete, from: ["4", "a", "40"], to: nil),
            operation(.insert, from: nil, to: ["5", "a", "50"]),
        ], on: driver))

        #expect(read.queries == [
            "SELECT [id], [v], TYPE_OF([v]) FROM [dbo].[settings] WHERE [id] = 2 OR [id] = 4",
        ])
        #expect(reads([
            operation(.update, from: ["1", "a", "10"], to: ["1", "b", "10"], writing: ["name"]),
            operation(.delete, from: ["", "a", "10"], to: nil),
        ], on: driver) == nil)
    }

    @Test("A type is kept only for the value it was read with, and only when it holds that value")
    func keepsTypesThatFit() async throws {
        let driver = VariantDriver()
        driver.types = [["4", "40", "varchar"], ["2", "masked", "int"], ["6", "changed", "varchar"]]
        let read = try #require(reads([
            operation(.update, from: ["2", "a", "masked"], to: ["2", "a", "x"], writing: ["v"]),
            operation(.delete, from: ["4", "a", "40"], to: nil),
            operation(.delete, from: ["6", "a", "60"], to: nil),
        ], on: driver))

        #expect(try await read.types(on: adapter(driver)) == [1: [2: "varchar"]])
    }

    private func save(on driver: VariantDriver) async throws -> DataWriteRun {
        var plan = DataWritePlan(
            scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: "dbo"),
            databaseType: .mssql,
            steps: [DataWriteStep(kind: .rowWrite, statement: ParameterizedStatement(sql: "DELETE", parameters: []))]
        )
        plan.valueTypeReads = reads([operation(.delete, from: ["4", "a", "40"], to: nil)], on: driver)
        return try await DataWriteExecutor.run(plan, commitMode: .automatic, on: adapter(driver))
    }

    @Test("A save reads the types inside its transaction, before its first write")
    func saveReadsBeforeWriting() async throws {
        let driver = VariantDriver()
        driver.types = [["4", "40", "int"]]
        let run = try await save(on: driver)

        #expect(run.valueTypes == [0: [2: "int"]])
        let read = try #require(driver.statements.firstIndex { $0.contains("TYPE_OF") })
        let write = try #require(driver.statements.firstIndex(of: "DELETE"))
        #expect(read < write)
    }

    @Test("A read that fails stops the save, since it can have ended the transaction")
    func failedReadStopsTheSave() async {
        let driver = VariantDriver()
        driver.readFails = true
        await #expect(throws: (any Error).self) { _ = try await save(on: driver) }
        #expect(!driver.statements.contains("DELETE"))
    }

    @Test("A restore writes each old value as the type it held, and a value with none is refused")
    func restoreWritesTheType() throws {
        let deleted = operation(.delete, from: ["4", "a", "40"], to: nil)
        func plan(_ operation: RowWriteOperation) throws -> RewindPlan {
            let record = RewindRecord(
                id: UUID(), historyId: nil, connectionId: UUID(), databaseType: .mssql, target: target,
                capturedAt: Date(timeIntervalSince1970: 0), generatedColumns: [], identityColumns: [],
                columnTypeNames: Self.typeNames, operations: [operation]
            )
            return try RewindPlanner(
                record: record,
                factory: RowChangeStatementFactory(
                    tableName: "settings", schemaName: "dbo", columns: ["id", "name", "v"], primaryKeyColumns: ["id"],
                    columnTypeNames: Self.typeNames, databaseType: .mssql, pluginDriver: VariantDriver()
                ),
                queryBuilder: TableQueryBuilder(
                    databaseType: .mssql, dialect: PluginMetadataRegistry.shared.snapshot(for: .mssql)?.editor.sqlDialect,
                    pagination: .offset, dialectQuote: { "[\($0)]" }
                )
            ).plan(currentRows: [])
        }

        #expect(try plan(deleted).rows.map(\.outcome) == [.notReversible(.typedValue)])
        let restore = try plan([deleted].recording(valueTypes: [0: [2: "int"]])[0])
        let statement = try #require(restore.statements.first)
        #expect(statement.sql.hasSuffix("([id], [name], [v]) VALUES (?, ?, TYPED('40', int))"))
        #expect(statement.parameterTypeNames == ["int", "nvarchar"])
        #expect(restore.historyStatements.first?.hasSuffix("([id], [name], [v]) VALUES (?, ?, ?)") == true)
    }

    @Test("A sql_variant written twice in one save is refused, since only its first old value's type was read")
    func columnWrittenTwiceIsRefused() {
        var twice = operation(.update, from: ["2", "a", "20"], to: ["2", "a", "y"], writing: ["v"])
        twice.valueTypes = [2: "int"]
        #expect(!twice.lacksValueType(databaseType: .mssql, columnTypeNames: Self.typeNames))
        twice.steps = [
            RowWriteStep(order: 0, columns: [2], before: ["20"], after: ["x"]),
            RowWriteStep(order: 1, columns: [2], before: ["x"], after: ["y"]),
        ]
        #expect(twice.lacksValueType(databaseType: .mssql, columnTypeNames: Self.typeNames))
    }
}
