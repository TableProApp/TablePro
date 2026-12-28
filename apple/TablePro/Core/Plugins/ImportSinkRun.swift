//
//  ImportSinkRun.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

internal struct ImportTransactionLostError: LocalizedError, Equatable {
    internal var errorDescription: String? {
        String(localized: "The server ended the import's transaction, so the import stopped.")
    }
}

internal final class ImportSinkRun: @unchecked Sendable {
    internal let run: ImportRun
    private let driver: DatabaseDriver
    private let databaseType: DatabaseType
    private let fileIndex: Int?
    private let targetTable: String?
    private let targetSchema: String?
    private let joinsTransaction: Bool
    private let commitMode: ConnectionCommitMode
    private let lock = NSLock()
    private var ownsTransaction = false
    private var leavesTransactionOpen = false
    private var transaction: AppWriteTransaction?
    private var disabledForeignKeys = false
    private var writesOutsideTransaction: Bool?
    private var finalized = false
    private var acknowledgedEnding: ImportTransactionOutcome = .untracked
    private var fileCommittedEarly = false
    private var fileRolledBack = false
    private var commitCheck: (@Sendable () async throws -> Void)?

    internal var transactionOutcome: ImportTransactionOutcome {
        lock.withLock {
            if acknowledgedEnding == .committed { return .committed }
            if fileCommittedEarly { return .committedBeforeRollback }
            if fileRolledBack { return .endedByFile }
            return acknowledgedEnding
        }
    }

    internal init(
        run: ImportRun,
        driver: DatabaseDriver,
        databaseType: DatabaseType,
        fileIndex: Int?,
        targetTable: String?,
        targetSchema: String?,
        joinsTransaction: Bool,
        commitMode: ConnectionCommitMode = .automatic
    ) {
        self.run = run
        self.driver = driver
        self.databaseType = databaseType
        self.fileIndex = fileIndex
        self.targetTable = targetTable
        self.targetSchema = targetSchema
        self.joinsTransaction = joinsTransaction
        self.commitMode = commitMode
    }

    internal func prepare() async throws {
        try await admitted(.begin) {
            if self.commitMode == .manual {
                let state = await self.driver.heldSessionTransactionState()
                try ManualCommit.refuseUnheldWrite(supportsTransactions: self.driver.supportsTransactions, sessionState: state)
            }
            if !self.run.snapshot.prepared {
                let state = await self.sessionState()
                self.run.record {
                    $0.prepared = true
                    $0.initialState = state
                    $0.currentState = state
                    $0.holder = state.holdsTransaction ? .joinedUser : .none
                    $0.uncertainHistory = state == .unknown
                    let grammar = SQLLexicalResolver.readings(
                        for: self.databaseType, session: self.driver.sessionLexicalState
                    ).execution
                    $0.unseenStatements = grammar.contains(.batchSeparatorLines)
                }
            }
            // A file whose table was emptied ahead of the rows already has its entry, with the delete in it.
            guard let fileIndex = self.fileIndex, self.run.snapshot.effects[fileIndex] == nil else { return }
            let heldTransaction = self.run.snapshot.currentState.holdsTransaction
            let rollback = await self.tableRollback()
            self.run.record {
                $0.effects[fileIndex] = ImportFileEffect(index: fileIndex, table: self.targetTable, rollback: rollback)
            }
            await self.observe()
            if heldTransaction, self.run.snapshot.currentState == .idle { throw ImportTransactionLostError() }
        }
    }

    private func tableRollback() async -> ImportTableRollback {
        guard driver.supportsTransactions else { return .nontransactional }
        guard let targetTable, DataSyncTransactionality.needsStorageEngines(databaseType) else {
            return .transactional
        }
        guard let metadata = try? await driver.fetchTableMetadata(tableName: targetTable, schema: targetSchema),
              let engine = metadata.engine, !engine.isEmpty else { return .unknown }
        return DataSyncTransactionality.cannotRollBack(storageEngine: engine, databaseType: databaseType)
            ? .nontransactional : .transactional
    }

    internal func data<T>(
        rows: Int = 0,
        writes: Bool = false,
        deletes: Bool = false,
        statement: String? = nil,
        interrupt: (@Sendable () -> Void)? = nil,
        operation: () async throws -> T
    ) async throws -> T {
        try await admitted(.data) {
            if writes, self.commitMode == .manual { try self.refuseWriteOutsideTransaction() }
            if let statement { self.noteStatement(statement) }
            if writes, let index = self.fileIndex {
                self.run.record { $0.effects[index]?.admittedWrite = true }
            }
            let before = self.run.snapshot.currentState
            let hadAuthority = self.lock.withLock { self.ownsTransaction }
            do {
                let value: T
                if let interrupt {
                    value = try await self.run.interruptible(by: interrupt, operation)
                } else {
                    value = try await operation()
                }
                if let index = self.fileIndex {
                    self.run.record {
                        $0.effects[index]?.submittedRows += rows
                        if statement != nil { $0.effects[index]?.statements += 1 }
                        if deletes { $0.effects[index]?.deletedRows = true }
                    }
                }
                if self.mayChangeTransactionState(statement, writes: writes, from: before) { await self.observe() }
                if let statement { self.noteCompletedStatement(statement, before: before, wasOwned: hadAuthority) }
                return value
            } catch {
                self.run.record {
                    $0.recordError(error)
                    if writes, let index = self.fileIndex { $0.effects[index]?.failedWrite = true }
                }
                await self.observe()
                throw error
            }
        }
    }

    // One admission for statements sent together; each that ran is recorded as `data` records one. Nil when the driver
    // declined them, and nothing was sent. Not interruptible: a Pause waits for the batch, as it waits for a statement.
    internal func statements(
        _ texts: [String],
        operation: () async throws -> [BatchedStatementOutcome]?
    ) async throws -> [BatchedStatementOutcome]? {
        try await admitted(.data) {
            if self.commitMode == .manual { try self.refuseWriteOutsideTransaction() }
            let before = self.run.snapshot.currentState
            let hadAuthority = self.lock.withLock { self.ownsTransaction }
            let answered: [BatchedStatementOutcome]?
            do {
                answered = try await operation()
            } catch {
                // A driver that throws may have sent some of them, as `data` assumes of a write that throws.
                self.run.record {
                    $0.recordError(error)
                    if let index = self.fileIndex {
                        $0.effects[index]?.admittedWrite = true
                        $0.effects[index]?.failedWrite = true
                    }
                }
                await self.observe()
                throw error
            }
            guard let outcomes = answered else { return nil }
            if let index = self.fileIndex {
                self.run.record { $0.effects[index]?.admittedWrite = true }
            }
            for (text, outcome) in zip(texts, outcomes) {
                self.noteStatement(text)
                switch outcome {
                case .succeeded:
                    if let index = self.fileIndex { self.run.record { $0.effects[index]?.statements += 1 } }
                case .failed(let error):
                    self.run.record {
                        $0.recordError(error)
                        if let index = self.fileIndex { $0.effects[index]?.failedWrite = true }
                    }
                }
            }
            let mayHaveMoved = outcomes.count < texts.count || outcomes.contains { !$0.succeeded }
                || texts.contains { self.mayChangeTransactionState($0, writes: true, from: before) }
            if mayHaveMoved { await self.observe() }
            for (text, outcome) in zip(texts, outcomes) where outcome.succeeded {
                self.noteCompletedStatement(text, before: before, wasOwned: hadAuthority)
            }
            return outcomes
        }
    }

    // Reading the state is a round trip on SQL Server, so it is read after a call only when the call can have moved
    // it. Inside a held transaction a row batch or a plain DML statement that succeeds can neither end it nor open
    // another. Outside one it can open one: Oracle, MySQL with autocommit off and SQL Server's implicit transactions
    // all start one at the first write. A failed call is read after, and so are the begin, the commit and the
    // rollback. So is a catalog read, which can swallow its own error after PostgreSQL has aborted the transaction.
    private func mayChangeTransactionState(_ statement: String?, writes: Bool, from before: ImportSessionState) -> Bool {
        guard before.holdsTransaction else { return true }
        guard let statement else { return !writes }
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        let keyword = QueryClassifier.leadingKeyword(of: statement, grammar: grammar)
        guard Self.plainDataKeywords.contains(keyword) else { return true }
        return ImportTransactionWords.mayNameOne(statement)
    }

    private static let plainDataKeywords: Set<String> = [
        "INSERT", "UPDATE", "DELETE", "SELECT", "WITH", "VALUES", "REPLACE", "COPY", "MERGE", "UPSERT", "TABLE"
    ]

    // Decided at the first write, before a GO line resets the holder: outside a transaction each statement commits.
    private func refuseWriteOutsideTransaction() throws {
        let holder = run.snapshot.holder
        let outside = lock.withLock { () -> Bool in
            if writesOutsideTransaction == nil { writesOutsideTransaction = holder == .none }
            return writesOutsideTransaction == true
        }
        if outside { throw ManualCommitUnwrappedImportRefusal() }
    }

    private func noteStatement(_ statement: String) {
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        if grammar.contains(.batchSeparatorLines) {
            lock.withLock { ownsTransaction = false }
            run.record { $0.holder = .none; $0.uncertainHistory = true }
        }
        let effect = CatalogChangeClassifier.effect(of: statement, databaseType: databaseType, grammar: grammar)
        let keyword = QueryClassifier.leadingKeyword(of: statement, grammar: grammar)
        if effect.endsTransaction || ["BEGIN", "START", "SAVEPOINT", "ROLLBACK", "ABORT"].contains(keyword) {
            run.record { $0.uncertainHistory = true }
        }
    }

    private func noteCompletedStatement(_ statement: String, before: ImportSessionState, wasOwned: Bool) {
        guard wasOwned else { return }
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        guard !grammar.contains(.batchSeparatorLines) else { return }
        let effect = CatalogChangeClassifier.effect(of: statement, databaseType: databaseType, grammar: grammar)
        let keyword = QueryClassifier.leadingKeyword(of: statement, grammar: grammar)
        let ended = before.holdsTransaction && run.snapshot.currentState == .idle
        let starts = ["BEGIN", "START"].contains(keyword)
        guard effect.endsTransaction || ended || starts else { return }
        lock.withLock {
            ownsTransaction = false
            if effect.endsTransaction || ended {
                if ["ROLLBACK", "ABORT"].contains(keyword) { fileRolledBack = true } else { fileCommittedEarly = true }
            }
        }
        run.record { $0.holder = .none; $0.uncertainHistory = true }
    }

    internal func session<T>(_ operation: () async throws -> T) async throws -> T {
        try await admitted(.session) {
            do {
                let value = try await operation()
                await self.observe(finalizing: true)
                return value
            } catch {
                self.run.record { $0.recordCleanupError(error); $0.uncertainHistory = true }
                await self.observe(finalizing: true)
                throw error
            }
        }
    }

    // True for a table the run emptied ahead of this file, which starts to fill it now.
    internal func startsOnEmptiedTable() async throws -> Bool {
        try await admitted(.data) {
            guard let fileIndex = self.fileIndex, let effect = self.run.snapshot.effects[fileIndex],
                  effect.deletedRows, effect.emptiedAhead else { return false }
            self.run.record { $0.effects[fileIndex]?.emptiedAhead = false }
            return true
        }
    }

    internal func checkpoint() async throws {
        try await admitted(.data) {}
    }

    // SQLite ignores the re-enable inside a held transaction, and a Roll Back undoes PostgreSQL's.
    internal func noteForeignKeysDisabled() {
        lock.withLock { disabledForeignKeys = true }
    }

    // False under Manual Commit, where the transaction this sink opened is the user's once the import ends.
    internal var commitsAtEnd: Bool { lock.withLock { !leavesTransactionOpen } }

    internal func checkBeforeCommit(_ check: @escaping @Sendable () async throws -> Void) {
        lock.withLock { commitCheck = check }
    }

    internal func begin() async throws {
        guard !joinsTransaction else { return }
        try await admitted(.begin) {
            let state = await self.driver.shieldedSessionTransactionState()
            if self.commitMode == .manual {
                guard !self.lock.withLock({ self.disabledForeignKeys }) else { throw ManualCommitForeignKeyRefusal() }
                try ManualCommit.refuseUnheldWrite(supportsTransactions: self.driver.supportsTransactions, sessionState: state)
            }
            let opened = try await AppWriteTransaction.begin(
                on: .host(self.driver), commitMode: self.commitMode, sessionState: state
            )
            guard opened.isOpen else {
                self.run.record { $0.currentState = ImportSessionState(state) }
                return
            }
            self.lock.withLock {
                self.transaction = opened
                self.ownsTransaction = true
                self.leavesTransactionOpen = !opened.owner.commitsAtEnd
            }
            self.run.record { $0.holder = .owned; $0.ending = nil }
            await self.observe()
        }
    }

    internal func commit() async throws {
        guard mayFinalize else { return }
        while true {
            guard try await run.admit(.commit) == .proceed else { return }
            let answered: Bool
            do {
                answered = try await commitAdmitted()
            } catch {
                run.release()
                throw error
            }
            run.release()
            if answered { return }
        }
    }

    // False when a Stop came during the probe: the COMMIT waits for the answer instead, and a Roll Back refuses it.
    private func commitAdmitted() async throws -> Bool {
        guard mayFinalize, let transaction = lock.withLock({ transaction }) else { return true }
        let read = await driver.shieldedSessionTransactionState()
        let state = ImportSessionState(read)
        guard Self.admitsCommit(run.currentPhase) else { return false }
        if state == .aborted {
            try await finishRollback()
            return true
        }
        if state == .idle {
            run.record { $0.uncertainHistory = true; $0.currentState = .idle; $0.ending = .unknown }
            _ = transaction.endedByServer()
            lock.withLock { acknowledgedEnding = .endedByServer }
            markFinalized()
            return true
        }
        if let commitCheck = lock.withLock({ commitCheck }) {
            do {
                try await commitCheck()
            } catch {
                // Here and not by the caller: after a Stop answered with Commit, the gate takes no rollback.
                try await finishRollback()
                throw error
            }
            guard Self.admitsCommit(run.currentPhase) else { return false }
        }
        // Manual Commit: the rows stay pending in a transaction that is now the user's, as a joined one is.
        if lock.withLock({ leavesTransactionOpen }) {
            _ = await transaction.commit()
            lock.withLock { ownsTransaction = false }
            run.record { $0.holder = .joinedUser; $0.currentState = state }
            markFinalized()
            return true
        }
        // The read above, which the pause gate covered: a second one would let a pause slip past it.
        let ended = await transaction.commit(knownState: read)
        markFinalized()
        switch ended.outcome {
        case .committed:
            await recordEnding(.committed)
            lock.withLock { acknowledgedEnding = .committed }
            return true
        case .rolledBack:
            run.record { $0.recordCleanupError(ended.failure ?? CancellationError()) }
            await recordEnding(.rolledBack)
            lock.withLock { acknowledgedEnding = .rolledBack }
            throw ended.failure ?? CancellationError()
        case .unconfirmed:
            run.record {
                $0.recordCleanupError(ended.failure ?? CancellationError())
                $0.ending = .unknown
                $0.uncertainHistory = true
            }
            lock.withLock { acknowledgedEnding = .unconfirmed }
        case .stillOpen:
            run.record { $0.recordCleanupError(ended.failure ?? CancellationError()); $0.ending = .unknown }
            await observe(finalizing: true)
        }
        throw WriteTransactionOutcomeError(outcome: ended.outcome, underlying: ended.failure)
    }

    private static func admitsCommit(_ phase: ImportRunPhase) -> Bool {
        switch phase {
        case .running, .stopping(.commit), .finished: true
        case .pausing, .paused, .stopping(.rollBack): false
        }
    }

    internal func rollback() async throws {
        guard mayFinalize else { return }
        guard try await run.admit(.rollback) == .proceed else { return }
        defer { run.release() }
        guard mayFinalize else { return }
        try await finishRollback()
    }

    private var mayFinalize: Bool {
        !joinsTransaction && lock.withLock { ownsTransaction && !finalized }
    }

    private func finishRollback() async throws {
        guard let transaction = lock.withLock({ transaction }) else { return }
        let state = ImportSessionState(await driver.shieldedSessionTransactionState())
        guard state != .idle else {
            run.record { $0.uncertainHistory = true; $0.currentState = .idle; $0.ending = .unknown }
            _ = transaction.endedByServer()
            lock.withLock { acknowledgedEnding = .endedByServer }
            markFinalized()
            return
        }
        let ended = await transaction.rollback()
        markFinalized()
        switch ended.outcome {
        case .rolledBack:
            if let failure = ended.failure { run.record { $0.recordCleanupError(failure) } }
            await recordEnding(.rolledBack)
            lock.withLock { acknowledgedEnding = .rolledBack }
        case .committed, .unconfirmed:
            lock.withLock { acknowledgedEnding = ended.outcome == .committed ? .committed : .unconfirmed }
        case .stillOpen:
            run.record { $0.recordCleanupError(ended.failure ?? CancellationError()); $0.ending = .unknown }
            await observe(finalizing: true)
            throw WriteTransactionOutcomeError(outcome: .stillOpen, underlying: ended.failure)
        }
    }

    private func recordEnding(_ ending: ImportLedger.Ending) async {
        let state = ImportSessionState(await driver.heldSessionTransactionState())
        run.record {
            $0.currentState = state
            $0.ending = state == .idle ? ending : .unknown
        }
    }

    private func markFinalized() {
        lock.withLock { finalized = true }
    }

    private func sessionState() async -> ImportSessionState {
        guard driver.supportsTransactions else { return .idle }
        return ImportSessionState(await driver.heldSessionTransactionState())
    }

    private func observe(finalizing: Bool = false) async {
        let state = await sessionState()
        let previous = run.snapshot.currentState
        if !finalizing, previous.holdsTransaction, state == .idle {
            let revoked = lock.withLock { () -> AppWriteTransaction?? in
                guard ownsTransaction else { return nil }
                ownsTransaction = false
                acknowledgedEnding = .endedByServer
                return .some(transaction)
            }
            if let revoked {
                _ = revoked?.endedByServer()
                run.record { $0.holder = .none }
            }
        }
        run.record { $0.observe(state, finalizing: finalizing) }
    }

    private func admitted<T>(_ kind: ImportCallKind, _ operation: () async throws -> T) async throws -> T {
        guard try await run.admit(kind) == .proceed else { throw PluginImportCancellationError() }
        defer { run.release() }
        return try await operation()
    }
}

// A unit led by DML can still hold more: T-SQL runs a batch with no `;` between its statements, and a procedure call
// can commit. Any word that can end, open or hand off a transaction, anywhere in the text, literals included, counts.
// PostgreSQL's END and ABORT end one too; an END that closes a CASE costs one extra read, never a missed one.
nonisolated enum ImportTransactionWords {
    private static let words: Set<String> = [
        "TRAN", "TRANSACTION", "COMMIT", "ROLLBACK", "SAVE", "SAVEPOINT", "EXEC", "EXECUTE", "CALL", "GO", "END", "ABORT"
    ]
    private static let longest = words.map(\.utf8.count).max() ?? 0

    static func mayNameOne(_ text: String) -> Bool {
        var word: [UInt8] = []
        word.reserveCapacity(longest)
        var tooLong = false
        func ends() -> Bool {
            defer { word.removeAll(keepingCapacity: true); tooLong = false }
            guard !tooLong, !word.isEmpty else { return false }
            return words.contains(String(bytes: word, encoding: .ascii) ?? "")
        }
        for byte in text.utf8 {
            let isLetter = (byte >= 0x41 && byte <= 0x5A) || (byte >= 0x61 && byte <= 0x7A)
            let isWordByte = isLetter || byte == 0x5F || (byte >= 0x30 && byte <= 0x39) || byte >= 0x80
            guard isWordByte else {
                if ends() { return true }
                continue
            }
            guard !tooLong else { continue }
            if word.count == longest || !isLetter {
                tooLong = true
                continue
            }
            word.append(byte & 0xDF)
        }
        return ends()
    }
}
