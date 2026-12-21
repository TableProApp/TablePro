//
//  ScriptAnsweringDriver.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit

/// A driver that answers a batch the way the SQL Server driver does, from whatever each test says the batch returned,
/// and records every text that reached it and through which call.
final class ScriptAnsweringDriver: DatabaseDriver, @unchecked Sendable {
    struct SentBatch: Equatable {
        let sql: String
        let rowCap: Int?
    }

    let connection: DatabaseConnection
    let sessionLexicalState: PluginSessionLexicalState?
    var status: ConnectionStatus = .connected
    var serverVersion: String? { nil }

    private let sendsBatchesWhole: Bool
    private let transactionState: PluginSessionTransactionState
    private let transactionStateAfterBatches: PluginSessionTransactionState?
    private let answer: @Sendable (String) -> QueryBatchResult
    private let statementAnswer: @Sendable (String) -> QueryResult
    private let lock = NSLock()
    private var batches: [SentBatch] = []
    private var byteLimits: [Int?] = []
    private var statements: [String] = []
    private var plans: [ExplainedPlan] = []

    struct ExplainedPlan: Equatable {
        let statement: String
        let variantId: String
    }

    init(
        connection: DatabaseConnection,
        sendsBatchesWhole: Bool = true,
        transactionState: PluginSessionTransactionState = .idle,
        transactionStateAfterBatches: PluginSessionTransactionState? = nil,
        sessionLexicalState: PluginSessionLexicalState? = nil,
        answer: @escaping @Sendable (String) -> QueryBatchResult = { _ in .empty },
        statementAnswer: @escaping @Sendable (String) -> QueryResult = { _ in
            ScriptAnsweringDriver.resultSet(columns: ["n"], rows: [["1"]])
        }
    ) {
        self.connection = connection
        self.sessionLexicalState = sessionLexicalState
        self.sendsBatchesWhole = sendsBatchesWhole
        self.transactionState = transactionState
        self.transactionStateAfterBatches = transactionStateAfterBatches
        self.answer = answer
        self.statementAnswer = statementAnswer
    }

    var sentBatches: [SentBatch] {
        lock.withLock { batches }
    }

    /// The byte limit each batch sent with a context was told, in order.
    var batchByteLimits: [Int?] {
        lock.withLock { byteLimits }
    }

    var sentStatements: [String] {
        lock.withLock { statements }
    }

    var explainedPlans: [ExplainedPlan] {
        lock.withLock { plans }
    }

    var supportsResultSetBatches: Bool { sendsBatchesWhole }

    func executeBatch(query: String, rowCap: Int?, parameters: [Any?]?) async throws -> QueryBatchResult? {
        guard sendsBatchesWhole else { return nil }
        lock.withLock { batches.append(SentBatch(sql: query, rowCap: rowCap)) }
        return answer(query)
    }

    func executeBatch(
        query: String,
        rowCap: Int?,
        parameters: [Any?]?,
        context: PluginStatementContext
    ) async throws -> QueryBatchResult? {
        lock.withLock { byteLimits.append(context.resultByteLimit) }
        return try await executeBatch(query: query, rowCap: rowCap, parameters: parameters)
    }

    /// What the session holds, and once a batch has reached it, what it holds after one when a test
    /// says that differs, the way a SQL Server `DROP` under implicit transactions opens one.
    func sessionTransactionState() async -> PluginSessionTransactionState {
        guard let transactionStateAfterBatches, !sentBatches.isEmpty else { return transactionState }
        return transactionStateAfterBatches
    }

    private func record(_ query: String) -> QueryResult {
        lock.withLock { statements.append(query) }
        return statementAnswer(query)
    }

    func explainPlan(statement: String, variantId: String) async throws -> QueryResult {
        lock.withLock { plans.append(ExplainedPlan(statement: statement, variantId: variantId)) }
        return Self.resultSet(columns: ["PLAN"], rows: [["[]"]])
    }

    func execute(query: String) async throws -> QueryResult { record(query) }
    func executeParameterized(query: String, parameters: [Any?]) async throws -> QueryResult { record(query) }
    func executeUserQuery(query: String, rowCap: Int?, parameters: [Any?]?) async throws -> QueryResult {
        record(query)
    }

    static func resultSet(columns: [String], rows: [[String]], isTruncated: Bool = false) -> QueryResult {
        var result = QueryResult(
            columns: columns,
            columnTypes: columns.map { _ in .text(rawType: nil) },
            rows: rows.map { row in row.map(PluginCellValue.fromOptional) },
            rowsAffected: 0,
            executionTime: 0,
            error: nil
        )
        result.isTruncated = isTruncated
        return result
    }

    static func batch(
        _ resultSets: [QueryResult],
        rowsAffected: Int = 0,
        errors: [PluginBatchError] = []
    ) -> QueryBatchResult {
        QueryBatchResult(
            resultSets: resultSets,
            rowsAffected: rowsAffected,
            errors: errors,
            discardedResultSetCount: 0,
            executionTime: 0
        )
    }

    func connect() async throws {}
    func disconnect() {}
    func testConnection() async throws -> Bool { true }
    func ping() async throws {}
    func cancelQuery() throws {}
    func applyQueryTimeout(_ seconds: Int) async throws {}

    func fetchTables(schema: String?) async throws -> [TableInfo] { [] }
    func fetchColumns(table: String, schema: String?) async throws -> [ColumnInfo] { [] }
    func fetchAllColumns(schema: String?) async throws -> [CatalogName: [ColumnInfo]] { [:] }
    func fetchIndexes(table: String, schema: String?) async throws -> [IndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [ForeignKeyInfo] { [] }
    func fetchDatabases() async throws -> [String] { [] }
    func fetchDatabaseMetadata(_ database: String) async throws -> DatabaseMetadata {
        DatabaseMetadata(
            id: database,
            name: database,
            tableCount: nil,
            sizeBytes: nil,
            lastAccessed: nil,
            isSystemDatabase: false,
            icon: "cylinder"
        )
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String { "" }
    func fetchTableMetadata(tableName: String, schema: String?) async throws -> TableMetadata {
        TableMetadata(
            tableName: tableName,
            dataSize: nil,
            indexSize: nil,
            totalSize: nil,
            avgRowLength: nil,
            rowCount: nil,
            comment: nil,
            engine: nil,
            collation: nil,
            createTime: nil,
            updateTime: nil
        )
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String { "" }
    func beginTransaction() async throws {}
    func commitTransaction() async throws {}
    func rollbackTransaction() async throws {}
}
