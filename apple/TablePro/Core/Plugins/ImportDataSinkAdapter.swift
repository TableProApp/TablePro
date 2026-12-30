import Foundation
import os
import TableProPluginKit
import TableProSQLFile
import TableProSQLGrammar

internal enum ImportTransactionOutcome: Equatable, Sendable {
    case untracked
    case committed
    case rolledBack
    case committedBeforeRollback
    case endedByServer
    case endedByFile
    // The connection went before the server answered the COMMIT.
    case unconfirmed
}

final class ImportDataSinkAdapter: PluginImportDataSink, @unchecked Sendable {
    let databaseTypeId: String
    let targetTable: String?
    private let targetSchema: String?

    private let importControl: ImportSinkRun?
    private let driver: DatabaseDriver
    private let databaseType: DatabaseType
    private let rowGenerator: SQLStatementGenerator?
    private let typedRowGenerator = OSAllocatedUnfairLock<SQLStatementGenerator?>(uncheckedState: nil)
    private let targetValues = OSAllocatedUnfairLock<ImportTargetValues?>(initialState: nil)
    private let knownTargetColumns: [ColumnInfo]?
    private let binaryText: ImportBinaryText?
    private let rowWriter: ImportRowWriter
    private let immutableColumns = OSAllocatedUnfairLock<Set<String>?>(initialState: nil)
    private let mappedColumns: Set<String>
    private let identityColumns = OSAllocatedUnfairLock<Set<String>>(initialState: [])
    private let identityInsert: IdentityInsertSession?

    private let isCancelled: @Sendable () -> Bool

    private let tableEditDialect: TableEditDialect?
    private let nameHazards = OSAllocatedUnfairLock<[String]>(initialState: [])
    private let ownsTransaction = OSAllocatedUnfairLock(initialState: false)
    private let transaction = OSAllocatedUnfairLock<AppWriteTransaction?>(initialState: nil)
    private let disabledForeignKeys = OSAllocatedUnfairLock(initialState: false)
    private let joinsTransaction: Bool
    private let commitMode: ConnectionCommitMode
    private let transactionRecord = OSAllocatedUnfairLock(initialState: TransactionRecord())

    private struct TransactionRecord {
        enum Ending {
            case committed
            case rolledBack
            case endedByServer
            case unconfirmed
        }

        var hasCommittedEarly = false
        var isEndedByFile = false
        var ending: Ending?
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ImportDataSinkAdapter")

    static func canWriteRows(into databaseType: DatabaseType) -> Bool {
        (try? SQLStatementGenerator(
            tableName: "t", columns: [], primaryKeyColumns: [], databaseType: databaseType
        )) != nil
    }

    init(
        driver: DatabaseDriver,
        databaseType: DatabaseType,
        targetTable: String? = nil,
        targetSchema: String? = nil,
        columnMapping: [String: String] = [:],
        sourceFields: Set<String> = [],
        rowWriting: ImportRowWriting = .insert,
        binaryText: ImportBinaryText? = nil,
        joinsTransaction: Bool = false,
        commitMode: ConnectionCommitMode = .automatic,
        importRun: ImportRun? = nil,
        fileIndex: Int? = 0,
        identityInsert: IdentityInsertSession? = nil,
        targetColumns: [ColumnInfo]? = nil,
        isCancelled: @escaping @Sendable () -> Bool = { false }
    ) {
        self.importControl = importRun.map {
            ImportSinkRun(run: $0, driver: driver, databaseType: databaseType, fileIndex: fileIndex,
                          targetTable: targetTable, targetSchema: targetSchema, joinsTransaction: joinsTransaction,
                          commitMode: commitMode)
        }
        self.commitMode = commitMode
        self.isCancelled = isCancelled
        self.binaryText = binaryText
        self.mappedColumns = Set(columnMapping.values)
        self.identityInsert = identityInsert
        self.knownTargetColumns = targetColumns
        self.rowWriter = ImportRowWriter(
            databaseTypeId: databaseType.rawValue,
            columnMapping: columnMapping,
            sourceFields: sourceFields,
            rowWriting: rowWriting
        )
        self.joinsTransaction = joinsTransaction
        self.driver = driver
        self.databaseType = databaseType
        self.tableEditDialect = TableEditDialect.of(databaseType)
        self.databaseTypeId = databaseType.rawValue
        self.targetTable = targetTable
        self.targetSchema = targetSchema
        if let targetTable, Self.canWriteRows(into: databaseType) {
            self.rowGenerator = Self.makeRowGenerator(
                table: targetTable, schema: targetSchema, databaseType: databaseType, driver: driver
            )
        } else {
            self.rowGenerator = nil
        }
    }

    // The driver's quoting, not the dialect's: ClickHouse reads a backslash escape inside backquotes.
    private static func makeRowGenerator(
        table: String,
        schema: String?,
        databaseType: DatabaseType,
        driver: DatabaseDriver,
        columnTypeNames: [String: String] = [:],
        insertOverridesSystemValue: Bool = false
    ) -> SQLStatementGenerator? {
        try? SQLStatementGenerator(
            tableName: table,
            schemaName: schema,
            columns: [],
            primaryKeyColumns: [],
            databaseType: databaseType,
            columnTypeNames: columnTypeNames,
            insertOverridesSystemValue: insertOverridesSystemValue,
            quoteIdentifier: driver.quoteIdentifier,
            typedLiteral: driver.literal,
            rowUpdateStatement: driver.rowUpdateStatement,
            rowDeleteStatement: driver.rowDeleteStatement
        )
    }

    // The driver gets each parameter's column type: Oracle stored `00123` bound to a VARCHAR2 as 123 without it, and
    // MySQL stores text bound to a BIT column as its bytes, so a 5 lands as 53.
    private func writingGenerator() async throws -> SQLStatementGenerator? {
        guard let rowGenerator, let targetTable else { return rowGenerator }
        if let typed = typedRowGenerator.withLockUnchecked({ $0 }) { return typed }
        let typeNames = try await targetColumnValues().typeNames
        let writesIdentity = !identityColumns.withLock { $0.isEmpty }
        let typed = Self.makeRowGenerator(
            table: targetTable, schema: targetSchema, databaseType: databaseType, driver: driver,
            columnTypeNames: typeNames,
            insertOverridesSystemValue: writesIdentity
                && ExplicitIdentityInsert.style(for: databaseType) == .overridingSystemValue
        ) ?? rowGenerator
        typedRowGenerator.withLockUnchecked { $0 = typed }
        return typed
    }

    // Read once per import, for the typed binding above and for what a file's text means in each column.
    private func targetColumnValues() async throws -> ImportTargetValues {
        if let known = targetValues.withLock({ $0 }) { return known }
        guard let targetTable else {
            throw PluginImportError.importFailed("No target table configured for row import")
        }
        // A BIT family and Oracle write wrong values without the types, and SQL Server and Dameng send INSERTs the
        // target refuses without them or the identity columns. Elsewhere the import goes on untyped, with the error
        // kept out of the run's list. The read comes before any delete, so a required one that fails leaves the rows
        // in place.
        let needsColumns = Self.requiresTargetColumns(databaseType, writesIdentity: identityInsert != nil)
        var skippedFailure: (any Error)?
        let heldTransaction = importControl?.run.snapshot.currentState.holdsTransaction == true
        let read: [ColumnInfo]? = if let knownTargetColumns {
            knownTargetColumns
        } else {
            try await importedData {
                do {
                    return try await self.driver.fetchColumns(table: targetTable, schema: self.targetSchema)
                } catch where !needsColumns && !(error is CancellationError) {
                    Self.logger.warning(
                        "Import writes untyped values: the target's columns could not be read: \(error.localizedDescription, privacy: .private)"
                    )
                    skippedFailure = error
                    return nil
                }
            }
        }
        if let skippedFailure, await readEndedTransaction(heldBefore: heldTransaction) { throw skippedFailure }
        // A driver can answer the columns after one of its reads ended the transaction.
        if heldTransaction, importControl?.run.snapshot.currentState == .idle { throw ImportTransactionLostError() }
        let values = ImportTargetValues(
            columns: (read ?? []).map {
                (name: $0.name, typeName: $0.typeNameForClassification, isGenerated: $0.isGenerated)
            },
            databaseType: databaseType,
            binaryText: binaryText
        )
        let alwaysGenerated = Set((read ?? []).filter { $0.identityKind == .always }.map(\.name))
        identityColumns.withLock { $0 = alwaysGenerated.intersection(mappedColumns) }
        targetValues.withLock { $0 = values }
        return values
    }

    // Whether the rows need the target's columns read first: a BIT family, Oracle and SQL Server's sql_variant bind by
    // type, and an engine that opens the identity column per session needs to know which column that is.
    static func requiresTargetColumns(_ databaseType: DatabaseType, writesIdentity: Bool) -> Bool {
        let family = SQLTypeFamily.of(databaseType)
        return family.readsBitsAsDecimal || family == .oracle || family == .mssql
            || (writesIdentity && ExplicitIdentityInsert.style(for: databaseType) != nil)
    }

    // A failed catalog read can end the transaction it ran in, as a deadlock victim's does. Rows written after it
    // would then commit one by one, so the import stops there instead.
    // A sink that joined a batch's transaction owns none of it, so the run's own record of the session says so.
    private func readEndedTransaction(heldBefore: Bool) async -> Bool {
        if let importControl {
            return importControl.transactionOutcome == .endedByServer
                || (heldBefore && !importControl.run.snapshot.currentState.holdsTransaction)
        }
        guard ownsTransaction.withLock({ $0 }) else { return false }
        return await sessionHoldsNoTransaction()
    }

    private func writingTarget() async throws -> ImportRowWriter.Target? {
        guard let targetTable, let generator = try await writingGenerator() else { return nil }
        return ImportRowWriter.Target(
            tableName: targetTable, statements: generator.importStatements, values: try await targetColumnValues()
        )
    }

    private var writerHost: ImportRowWriter.Host {
        ImportRowWriter.Host(
            execute: { statement, purpose in try await self.runWriterStatement(statement, purpose) },
            columnsUpdateCannotSet: { try await self.columnsUpdateCannotSet() },
            isCancelled: isCancelled,
            prepareInsert: { try await self.setIdentityInsert(forInserting: $0) }
        )
    }

    // Follows the columns of each INSERT: with the setting on, SQL Server refuses one that leaves the identity column
    // out, which a JSON row may.
    private func setIdentityInsert(forInserting columns: [String]) async throws {
        guard let identityInsert, let rowGenerator,
              ExplicitIdentityInsert.style(for: databaseType) == .identityInsertSession else { return }
        guard identityColumns.withLock({ !$0.isDisjoint(with: columns) }) else {
            guard !identityInsert.isOff else { return }
            return try await importedData { try await identityInsert.turnOff() }
        }
        let statements = ExplicitIdentityInsert.sessionStatements(for: rowGenerator.qualifiedTableName)
        guard !identityInsert.isOn(for: statements) else { return }
        try await importedData { try await identityInsert.turnOn(statements) }
    }

    // Before anything is deleted, so a read that fails stops the transfer while the target still has its rows.
    @discardableResult
    func readTargetColumns() async throws -> [String: String] {
        try await targetColumnValues().typeNames
    }

    // Once per file, inside the import's transaction and before Delete existing rows or the first row, so the read
    // runs through the import's own session gate and outside any per-row Skip and Continue.
    func prepareRowWrites() async throws {
        guard rowGenerator != nil else { return }
        _ = try await targetColumnValues()
    }

    // On every exit of one table's rows, after the transaction this sink opened for them has ended.
    func closeIdentityInsert() async {
        guard let identityInsert, !identityInsert.isOff else { return }
        try? await withImportSession { await identityInsert.close() }
    }

    // After a table that succeeded: an OFF refused twice stops the transfer before the next table is touched.
    func finishIdentityInsert() async throws {
        await closeIdentityInsert()
        guard let identityInsert, !identityInsert.isOff else { return }
        try await withImportSession { try await identityInsert.turnOff() }
    }

    private func runWriterStatement(
        _ statement: SQLImportStatement,
        _ purpose: ImportRowWriter.Purpose
    ) async throws -> [[String?]] {
        let parameterized = ParameterizedStatement(statement)
        let driver = self.driver
        func sendStatement() async throws -> QueryResult {
            try await driver.executeParameterized(
                query: parameterized.sql, parameters: parameterized.parameters, context: parameterized.context
            )
        }
        switch purpose {
        case .matchProbe:
            let result = try await importedData { try await sendStatement() }
            return result.rows.map { $0.map(\.asText) }
        case .write(let rows):
            _ = try await importedData(rows: rows, writes: true) { try await sendStatement() }
            return []
        }
    }

    func execute(statement: String) async throws {
        try await execute(statement: statement, line: 1)
    }

    var rowTally: ImportRowTally {
        rowWriter.tally
    }

    var transactionOutcome: ImportTransactionOutcome {
        if let importControl { return importControl.transactionOutcome }
        return transactionRecord.withLock { record in
            switch record.ending {
            case .committed:
                return .committed
            case _ where record.hasCommittedEarly:
                return .committedBeforeRollback
            case _ where record.isEndedByFile:
                return .endedByFile
            case .rolledBack:
                return .rolledBack
            case .endedByServer:
                return .endedByServer
            case .unconfirmed:
                return .unconfirmed
            case nil:
                return .untracked
            }
        }
    }

    var nameHazardStatements: [String] {
        nameHazards.withLock { $0 }
    }

    // Read before the statement runs: one that fails part way can already have made a temporary table.
    private func noteNameHazards(in text: String, grammar: SQLLexicalGrammar) {
        guard let tableEditDialect else { return }
        let statements = grammar.contains(.batchSeparatorLines)
            ? SQLStatementScanner.executableStatements(in: text, grammar: grammar).map(\.sql)
            : [text]
        let hazards = statements.filter {
            TableEditStatementParser.parse($0, dialect: tableEditDialect, grammar: grammar).changesNameHazards
        }
        guard !hazards.isEmpty else { return }
        nameHazards.withLock { $0 += hazards }
    }

    func execute(statement: String, line: Int) async throws {
        // The file's own statements change how the session reads the next one.
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        try await importedData(writes: true, statement: statement) {
            self.noteNameHazards(in: statement, grammar: grammar)
            try await self.send(statement, line: line, grammar: grammar)
            await self.noteTransactionEnd(after: statement, grammar: grammar)
        }
    }

    // A write or definition alone: no transaction boundary, no setting, one statement as this session splits it.
    func batches(_ statement: String) -> Bool {
        guard driver.supportsStatementBatches, Self.readsAlike(statement, session: driver.sessionLexicalState) else {
            return false
        }
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        guard !grammar.contains(.batchSeparatorLines),
              Self.batchedKeywords.contains(QueryClassifier.leadingKeyword(of: statement, grammar: grammar)),
              !CatalogChangeClassifier.effect(of: statement, databaseType: databaseType, grammar: grammar).endsTransaction,
              statement.range(of: "set_config", options: .caseInsensitive) == nil
        else { return false }
        return SQLStatementScanner.executableStatements(in: statement, grammar: grammar).count == 1
    }

    // A read is left out because a call in one is how a dump changes a setting.
    private static let batchedKeywords: Set<String> = [
        "INSERT", "UPDATE", "DELETE", "CREATE", "ALTER", "DROP", "COMMENT", "GRANT", "REVOKE", "TRUNCATE",
    ]

    private static let backslashEscapes: SQLLexicalFeatures = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backslashEscapesInBackticks,
    ]

    // The file is split ahead of what runs, so a waiting statement must split the same under every reading the session
    // can switch to. The only switches a session reports are backslash escapes, and text without a backslash reads
    // alike under each.
    private static func readsAlike(_ statement: String, session: PluginSessionLexicalState?) -> Bool {
        guard let determined = session?.determined, !determined.isEmpty else { return true }
        return backslashEscapes.isSuperset(of: determined) && !statement.utf8.contains(UInt8(ascii: "\\"))
    }

    func execute(statements: [PluginImportStatement], readAhead: Bool) async throws {
        let readingRules = driver.sessionLexicalState
        try await run(statements)
        // The element the file was read for was split under the rules in force before these ran.
        guard !readAhead || driver.sessionLexicalState == readingRules else {
            throw PluginImportBatchFailure(index: statements.count, underlying: ImportReadingRulesChanged())
        }
    }

    private func run(_ statements: [PluginImportStatement]) async throws {
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        let texts = statements.map(\.text)
        let driver = self.driver
        let send: () async throws -> [BatchedStatementOutcome]? = {
            try await driver.executeStatements(texts.map { BatchedStatement(sql: $0, context: Self.fileStatement) })
        }
        let answered = if let importControl {
            try await importControl.statements(texts, operation: send)
        } else {
            try await send()
        }
        // Declined, as outside a transaction block: each goes alone, through its own admission.
        guard let outcomes = answered else {
            for (index, statement) in statements.enumerated() {
                do {
                    try await execute(statement: statement.text, line: statement.line)
                } catch {
                    throw PluginImportBatchFailure(index: index, underlying: error)
                }
            }
            return
        }
        for (index, (statement, outcome)) in zip(statements, outcomes).enumerated() {
            noteNameHazards(in: statement.text, grammar: grammar)
            if case .failed(let error) = outcome { throw PluginImportBatchFailure(index: index, underlying: error) }
            await noteTransactionEnd(after: statement.text, grammar: grammar)
        }
        guard outcomes.count >= statements.count else {
            throw PluginImportBatchFailure(
                index: outcomes.count,
                underlying: DatabaseError.queryFailed(String(localized: "The driver did not report every statement it was sent."))
            )
        }
    }

    // The driver's Stop ends a copy at once (a CopyFail, and a cancel request when the server takes no data).
    func copyFromStandardInput(statement: String, line: Int, rows: PluginCopyData) async throws {
        guard driver.supportsCopyFromStandardInput else { throw SQLFileParseError.copyFromStandardInput(line: line) }
        let driver = self.driver
        try await importedData(writes: true, statement: statement, interrupt: { try? driver.cancelQuery() }) {
            _ = try await driver.copyFromStandardInput(statement: statement, rows: rows, context: nil)
        }
    }

    // A file's statement may not reach other files: SQLite runs it without ATTACH or VACUUM INTO, and an in-process
    // DuckDB with its external access off.
    static var fileStatement: PluginStatementContext {
        var context = PluginStatementContext()
        context.allowsServerCode = false
        return context
    }

    // T-SQL scopes a variable and a TRY...CATCH to its batch, so a batch goes whole where the driver can send it so.
    private func send(_ statement: String, line: Int, grammar: SQLLexicalGrammar) async throws {
        guard grammar.contains(.batchSeparatorLines) else {
            _ = try await driver.execute(query: statement, context: Self.fileStatement)
            return
        }
        if driver.supportsResultSetBatches,
           let answer = try await driver.executeBatch(query: statement, rowCap: Self.batchRowCap, parameters: nil) {
            guard let failure = BatchErrorText.describe(answer.errors, batchStartLine: line) else { return }
            throw DatabaseError.queryFailed(failure)
        }
        for batchStatement in SQLStatementScanner.executableStatements(in: statement, grammar: grammar) {
            guard !isCancelled() else { throw PluginImportCancellationError() }
            _ = try await driver.execute(query: batchStatement.sql, context: Self.fileStatement)
        }
    }

    private static let batchRowCap = 1

    func insertRow(_ values: [String: PluginCellValue]) async throws {
        guard let targetTable else {
            throw PluginImportError.importFailed("No target table configured for row import")
        }
        guard let target = try await writingTarget() else {
            throw PluginImportError.importFailed("Could not resolve SQL dialect for \(targetTable)")
        }
        try await rowWriter.insertRow(values, into: target, host: writerHost)
    }

    func insertRows(_ rows: [[String: PluginCellValue]]) async throws {
        try await insertRows(rows, valueTypes: [])
    }

    func insertRows(_ rows: [[String: PluginCellValue]], valueTypes: [[String: String]]) async throws {
        guard targetTable != nil else {
            throw PluginImportError.importFailed("No target table configured for row import")
        }
        guard let target = try await writingTarget() else {
            throw PluginImportError.importFailed("Could not resolve SQL dialect for row import")
        }
        try await rowWriter.insertRows(rows, valueTypes: valueTypes, into: target, host: writerHost)
    }

    // Takes a row as far as its INSERT and sends nothing, so what only the app refuses comes up before any delete.
    // Answers the rows of each INSERT, with the values it would send.
    func checkRows(_ rows: [[String: PluginCellValue]]) async throws -> [[ImportFillCheck.Row]] {
        guard let targetTable, let target = try await writingTarget() else {
            throw PluginImportError.importFailed("Could not resolve SQL dialect for \(targetTable ?? "row import")")
        }
        var sizes: [Int] = []
        try await rowWriter.insertRows(rows, into: target, host: ImportRowWriter.Host(
            execute: { _, purpose in
                try await self.importCheckpoint()
                if case .write(let count) = purpose { sizes.append(count) }
                return []
            },
            columnsUpdateCannotSet: { [] },
            isCancelled: isCancelled
        ))
        var converted = try rows.map { row -> ImportFillCheck.Row in
            let (columns, values) = rowWriter.mappedColumnsAndValues(row)
            return (columns, try target.values.values(values, columns: columns))
        }[...]
        return sizes.map { size in
            defer { converted = converted.dropFirst(size) }
            return Array(converted.prefix(size))
        }
    }

    // Rows already in column order, written in the same budgeted batches as a mapped import.
    func insertRows(
        columns: [String],
        values rows: [[PluginCellValue]],
        onWrite: (Int) -> Void = { _ in }
    ) async throws {
        guard rowGenerator != nil else {
            throw PluginImportError.importFailed("No target table configured for row import")
        }
        guard !columns.isEmpty, !rows.isEmpty, let target = try await writingTarget() else { return }
        try await rowWriter.insertRows(columns: columns, values: rows, into: target, host: writerHost, onWrite: onWrite)
    }

    static func foldedKeyValue(_ value: PluginCellValue) -> String {
        ImportRowWriter.foldedKeyValue(value)
    }

    private func columnsUpdateCannotSet() async throws -> Set<String> {
        if let known = immutableColumns.withLock({ $0 }) { return known }
        guard let targetTable else { return [] }
        let fetched = try await importedData {
            try await self.driver.fetchImmutableColumns(table: targetTable, schema: self.targetSchema)
        }
        immutableColumns.withLock { $0 = fetched }
        return fetched
    }

    func mappedColumnsAndValues(_ values: [String: PluginCellValue]) -> ([String], [PluginCellValue]) {
        rowWriter.mappedColumnsAndValues(values)
    }

    func deleteAllRowsFromTargetTable() async throws {
        guard targetTable != nil, let rowGenerator else {
            throw PluginImportError.importFailed("No target table configured for row import")
        }
        if try await importControl?.startsOnEmptiedTable() == true { return }
        let statement = try rowWriter.clearingStatement(using: rowGenerator.importStatements)
        // A caller that did not prepare the rows still reads the columns while the target holds its rows.
        _ = try await targetColumnValues()
        try await importedData(writes: true, deletes: true) {
            _ = try await self.driver.execute(query: statement)
        }
    }

    // Before a delete the server checks row by row: with these keys at NULL, nothing in the table points at a row.
    func clearColumnsInTargetTable(_ columns: [String]) async throws {
        guard targetTable != nil, let statement = rowGenerator?.importStatements.clearColumnsStatement(columns) else {
            throw PluginImportError.importFailed("No target table configured for row import")
        }
        // As before a delete: a column read that fails stops here, while the table still has its rows.
        _ = try await targetColumnValues()
        try await importedData(writes: true) {
            _ = try await self.driver.execute(query: statement)
        }
    }

    // False for a transaction this sink joined, which a failure here does not roll back.
    var holdsOwnTransaction: Bool {
        ownsTransaction.withLock { $0 }
    }

    func beginTransaction() async throws {
        if let importControl { return try await importControl.begin() }
        guard !joinsTransaction else { return }
        if commitMode == .manual {
            let state = await driver.shieldedSessionTransactionState()
            guard !disabledForeignKeys.withLock({ $0 }) else { throw ManualCommitForeignKeyRefusal() }
            try ManualCommit.refuseUnheldWrite(supportsTransactions: driver.supportsTransactions, sessionState: state)
        }
        transactionRecord.withLock { $0 = TransactionRecord() }
        let identityInsert = self.identityInsert
        let opened = try await AppWriteTransaction.begin(
            on: .host(driver),
            commitMode: commitMode,
            isStopped: isCancelled,
            onEnd: identityInsert.map { session in { @Sendable outcome in session.record(outcome) } }
        )
        transaction.withLock { $0 = opened }
        ownsTransaction.withLock { $0 = opened.isOpen }
    }

    // Manual Commit leaves the imported rows pending in the transaction the user commits.
    func commitTransaction() async throws {
        if let importControl { return try await importControl.commit() }
        // One already ended was reported by the call that ended it.
        guard let opened = transaction.withLock({ $0 }), opened.ending == nil else { return }
        let ended = await opened.commit()
        record(Self.ending(of: ended.outcome))
        try ended.check()
    }

    func rollbackTransaction() async throws {
        if let importControl { return try await importControl.rollback() }
        guard let opened = transaction.withLock({ $0 }), opened.ending == nil else { return }
        if opened.isOpen, await sessionHoldsNoTransaction() {
            Self.logger.info("Import transaction was already ended by the server; no rollback sent")
            _ = opened.endedByServer()
            record(.endedByServer)
            return
        }
        let ended = await opened.rollback()
        record(Self.ending(of: ended.outcome))
        if ended.leftOpen { throw WriteTransactionOutcomeError(outcome: .stillOpen, underlying: ended.failure) }
    }

    // What became of a transaction this sink opened; one it joined or never opened stays untracked.
    private func record(_ ending: TransactionRecord.Ending?) {
        let owned = ownsTransaction.withLock { owned in
            defer { owned = false }
            return owned
        }
        guard owned else { return }
        transactionRecord.withLock { $0.ending = ending }
    }

    private static func ending(of outcome: WriteTransactionOutcome) -> TransactionRecord.Ending? {
        switch outcome {
        case .committed: .committed
        case .rolledBack: .rolledBack
        case .unconfirmed: .unconfirmed
        case .stillOpen: nil
        }
    }

    // After a success only; the session state is asked only where DDL commits, since SQL Server answers with a query.
    private func noteTransactionEnd(after statement: String, grammar: SQLLexicalGrammar) async {
        guard ownsTransaction.withLock({ $0 }) else { return }
        switch fileTransactionEnd(of: statement, grammar: grammar) {
        case .commit:
            transactionRecord.withLock { $0.hasCommittedEarly = true }
        case .rollback:
            transactionRecord.withLock { $0.isEndedByFile = true }
        case nil:
            guard !driver.supportsTransactionalDDL, await sessionHoldsNoTransaction() else { return }
            transactionRecord.withLock { $0.hasCommittedEarly = true }
        }
    }

    private enum FileTransactionEnd {
        case commit
        case rollback
    }

    private func fileTransactionEnd(of statement: String, grammar: SQLLexicalGrammar) -> FileTransactionEnd? {
        let effect = CatalogChangeClassifier.effect(of: statement, databaseType: databaseType, grammar: grammar)
        guard effect.endsTransaction else { return nil }
        let keyword = QueryClassifier.leadingKeyword(of: statement, grammar: grammar)
        return Self.rollbackKeywords.contains(keyword) ? .rollback : .commit
    }

    private static let rollbackKeywords: Set<String> = ["ROLLBACK", "ABORT"]

    private func sessionHoldsNoTransaction() async -> Bool {
        switch await driver.heldSessionTransactionState() {
        case .idle, .holdsSessionLocks:
            return true
        case .inTransaction, .abortedTransaction, .unknown:
            return false
        @unknown default:
            return false
        }
    }

    func disableForeignKeyChecks() async throws {
        guard let statements = driver.foreignKeyDisableStatements() else { return }
        for stmt in statements {
            try await withImportSession {
                _ = try await self.driver.execute(query: stmt)
            }
        }
        disabledForeignKeys.withLock { $0 = true }
        importControl?.noteForeignKeysDisabled()
    }

    func enableForeignKeyChecks() async throws {
        guard let statements = driver.foreignKeyEnableStatements() else { return }
        for stmt in statements {
            try await withImportSession {
                _ = try await self.driver.execute(query: stmt)
            }
        }
    }

    func recordImportError(_ error: any Error) async {
        guard let importControl else { return }
        try? await importControl.session { importControl.run.record { $0.recordError(error) } }
    }

    func prepareImportRun() async throws {
        if let importControl { return try await importControl.prepare() }
        guard commitMode == .manual else { return }
        let state = await driver.heldSessionTransactionState()
        try ManualCommit.refuseUnheldWrite(supportsTransactions: driver.supportsTransactions, sessionState: state)
    }

    func importCheckpoint() async throws {
        try await importControl?.checkpoint()
    }

    func withImportSession<T>(_ operation: () async throws -> T) async throws -> T {
        if let importControl { return try await importControl.session(operation) }
        return try await operation()
    }

    // A read the run's own checks make, stopped and paused like the rows.
    func withImportRead<T>(_ operation: () async throws -> T) async throws -> T {
        let heldTransaction = importControl?.run.snapshot.currentState.holdsTransaction == true
        let value = try await importedData(operation: operation)
        // A read that failed quietly can have ended the transaction, and the deletes after it would commit one by one.
        if await readEndedTransaction(heldBefore: heldTransaction) {
            throw ImportTransactionLostError()
        }
        return value
    }

    var commitsAtEnd: Bool { importControl?.commitsAtEnd ?? true }

    // Runs before every COMMIT this sink sends, one a Stop asked for included. Rows it refuses are rolled back.
    func checkBeforeCommit(_ check: @escaping @Sendable () async throws -> Void) {
        importControl?.checkBeforeCommit(check)
    }

    private func importedData<T>(
        rows: Int = 0,
        writes: Bool = false,
        deletes: Bool = false,
        statement: String? = nil,
        interrupt: (@Sendable () -> Void)? = nil,
        operation: () async throws -> T
    ) async throws -> T {
        if let importControl {
            return try await importControl.data(
                rows: rows, writes: writes, deletes: deletes, statement: statement, interrupt: interrupt,
                operation: operation
            )
        }
        return try await operation()
    }
}

internal struct ImportReadingRulesChanged: LocalizedError {
    var errorDescription: String? {
        String(localized: """
            Statements sent together changed how the database reads text after the import had read past them, so the \
            import stopped there. Import the file again with Wrap in transaction turned off.
            """)
    }
}
