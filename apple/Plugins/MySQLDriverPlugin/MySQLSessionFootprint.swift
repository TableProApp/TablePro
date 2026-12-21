//
//  MySQLSessionFootprint.swift
//  MySQLDriverPlugin
//
//  What a session is holding that reconnecting would destroy, tracked from the statements
//  that go through it.
//

import Foundation
import TableProPluginKit

/// Everything a MySQL session accumulates that a close and reconnect silently throws away.
///
/// Measured against MySQL 8.4.11 and MariaDB 12.3.3: a reconnect loses the selected database,
/// every `SET SESSION` value, every user variable, every `TEMPORARY` table, every prepared
/// statement, every `GET_LOCK` advisory lock and `LAST_INSERT_ID`, and rolls an open transaction
/// back reporting success.
///
/// The open transaction is the server's own answer, from the status flags it puts in every reply
/// (`observeServerTransaction`). The rest is read from the statement text, because MySQL will not
/// answer those. Measured on MySQL 8.4.11, a user granted only its own database is refused on
/// every table that would report them: error 1142 on
/// `performance_schema.user_variables_by_thread`, `prepared_statements_instances`,
/// `metadata_locks` and `events_transactions_current`, and error 1227 on
/// `information_schema.INNODB_TRX` and `INNODB_TEMP_TABLE_INFO`. Asking would therefore work only
/// for a privileged user, and `GET_LOCK` has no enumeration for anybody. Reading the statements
/// costs no privilege, needs no round trip, and behaves the same on MariaDB.
///
/// Every ambiguity resolves toward "the session is holding something". The cost of that is only
/// that a connection keeps its slot, which is what happens today; the cost of the opposite is
/// destroying a user's transaction or temporary table without telling them.
nonisolated struct MySQLSessionFootprint: Equatable {
    private(set) var hasOpenTransaction = false
    private(set) var hasTemporaryTables = false
    private(set) var hasUserVariables = false
    private(set) var hasPreparedStatements = false
    private(set) var hasAdvisoryLocks = false
    private(set) var hasLockedTables = false
    private(set) var hasOpenHandlers = false
    private(set) var hasSessionSettings = false

    /// A `USE` the user ran themselves. The driver's own database switch does not come through
    /// here, because it records the database it moved to and every reconnect connects to that one;
    /// a `USE` typed into the editor does not, so a reconnect silently puts the session back on
    /// the database the driver still thinks it is on.
    private(set) var hasChangedDatabase = false

    /// A `CALL` runs a body this driver never sees, and a routine is free to create a temporary
    /// table, take a lock or open a transaction. Opaque is the only honest reading.
    private(set) var ranOpaqueRoutine = false

    /// The driver's own session scopes still open. They set `sql_mode` and `time_zone` as driver setup, which never
    /// passes through `observe`, and a reconnect would carry on without them.
    private(set) var heldSessionScopes = 0

    // Candidates only: `SHOW CREATE TABLE` on the session decides which are still temporary.
    private(set) var temporaryTableNames: [String] = []

    var isClean: Bool {
        self == MySQLSessionFootprint()
    }

    /// Why the session cannot be released, in the user's language, or nil when it can.
    var blockingReason: String? {
        if heldSessionScopes > 0 {
            return String(localized: "TablePro is reading or writing rows on this connection with settings of its own.")
        }
        if hasOpenTransaction {
            return String(localized: "This connection has an open transaction. Commit or roll it back first.")
        }
        if hasTemporaryTables {
            return String(localized: "This connection has temporary tables, which reconnecting would delete.")
        }
        if hasLockedTables {
            return String(localized: "This connection holds table locks, which reconnecting would release.")
        }
        if hasAdvisoryLocks {
            return String(localized: "This connection holds advisory locks, which reconnecting would release.")
        }
        if hasOpenHandlers {
            return String(localized: "This connection has open HANDLER cursors, which reconnecting would close.")
        }
        if hasPreparedStatements {
            return String(localized: "This connection has prepared statements, which reconnecting would discard.")
        }
        if hasUserVariables {
            return String(localized: "This connection has session variables set, which reconnecting would clear.")
        }
        if hasSessionSettings {
            return String(localized: "This connection has session settings changed, which reconnecting would reset.")
        }
        if hasChangedDatabase {
            return String(localized: "This connection switched database with USE, which reconnecting would undo.")
        }
        if ranOpaqueRoutine {
            return String(localized: "This connection called a stored routine, so TablePro cannot tell what the session is holding.")
        }
        return nil
    }

    /// `lexicalFeatures` are the connection's own, so a `;` inside a Databend `$$` body or a string the session's
    /// `NO_BACKSLASH_ESCAPES` closes early is split where the server splits it.
    mutating func observe(_ sql: String, lexicalFeatures: SQLLexicalFeatures) {
        for statement in SQLStatementSplitting.statements(in: sql, lexicalFeatures: lexicalFeatures) {
            observeDatabaseMove(statement)
            let bodies = Self.executableBodies(of: statement)
            if !bodies.isComplete {
                ranOpaqueRoutine = true
            }
            let readings = bodies.readings.map { body in
                var reading = self
                reading.observeReading(body, lexicalFeatures: lexicalFeatures)
                return reading
            }
            self = readings.dropFirst().reduce(readings[0]) { $0.holding($1) }
        }
    }

    private mutating func observeDatabaseMove(_ statement: String) {
        let move = MySQLDatabaseMoveScan.move(of: statement)
        hasChangedDatabase = hasChangedDatabase || move.changesDatabase
        ranOpaqueRoutine = ranOpaqueRoutine || move.runsOpaqueCode
    }

    // A reading can hold statements the split above kept inside the comment, as one whose `#` hid a `*/` does when
    // the server skips it, so each is split again.
    private mutating func observeReading(_ body: String, lexicalFeatures: SQLLexicalFeatures) {
        let statements = SQLStatementSplitting.statements(in: body, lexicalFeatures: lexicalFeatures)
        guard statements.count > 1 else {
            observeTransaction(body, lexicalFeatures: lexicalFeatures)
            observeStatement(body)
            observeTemporaryTableNames(body)
            return
        }
        for statement in statements {
            observe(statement, lexicalFeatures: lexicalFeatures)
        }
    }

    // Holds what either holds, so a reading that clears a flag never clears it for a server that ran the other one.
    private func holding(_ other: MySQLSessionFootprint) -> MySQLSessionFootprint {
        var merged = self
        merged.hasOpenTransaction = hasOpenTransaction || other.hasOpenTransaction
        merged.hasTemporaryTables = hasTemporaryTables || other.hasTemporaryTables
        merged.hasUserVariables = hasUserVariables || other.hasUserVariables
        merged.hasPreparedStatements = hasPreparedStatements || other.hasPreparedStatements
        merged.hasAdvisoryLocks = hasAdvisoryLocks || other.hasAdvisoryLocks
        merged.hasLockedTables = hasLockedTables || other.hasLockedTables
        merged.hasOpenHandlers = hasOpenHandlers || other.hasOpenHandlers
        merged.hasSessionSettings = hasSessionSettings || other.hasSessionSettings
        merged.hasChangedDatabase = hasChangedDatabase || other.hasChangedDatabase
        merged.ranOpaqueRoutine = ranOpaqueRoutine || other.ranOpaqueRoutine
        merged.heldSessionScopes = max(heldSessionScopes, other.heldSessionScopes)
        for name in other.temporaryTableNames where !merged.temporaryTableNames.contains(name) {
            merged.temporaryTableNames.append(name)
        }
        return merged
    }

    /// The server's own answer, taken from the status flags in its last reply, which is exact
    /// where reading the statements is a guess. Measured on MySQL 8.4.11: `SET autocommit = 0`
    /// followed by a plain `SELECT` reports a transaction that appears nowhere in the text, and so
    /// do `/*!40101 BEGIN */` and `XA START 'x'`. It is applied after the statement has run, so
    /// the text-derived guess is what stands until the reply arrives.
    mutating func observeServerTransaction(isOpen: Bool) {
        hasOpenTransaction = isOpen
    }

    /// A statement the server refused held nothing, and `LOCK TABLES` releases what the session
    /// held before it acquires anything. Measured on MySQL 8.4 with `lock_wait_timeout = 1`: after
    /// `LOCK TABLES t WRITE` a second session's `INSERT` failed with error 1205, and after a
    /// following `LOCK TABLES nonexistent WRITE` (error 1146) the same `INSERT` went through.
    ///
    /// Only the lock flag is taken back. The rest of the footprint stays set, because a statement
    /// that failed can still have created a temporary table, opened a transaction or moved a
    /// session setting on its way to failing.
    ///
    /// The failure names the whole text that was sent, not the statement inside it that the server
    /// refused, so only a single statement is provably the one that failed. A server runs a batch
    /// in order and stops at the first refusal, so `LOCK TABLES t WRITE; INSERT INTO t VALUES (bad)`
    /// holds the lock and fails on the `INSERT`: clearing the flag for any `LOCK TABLES` anywhere in
    /// the text released a lock the session was still holding, and the idle release then handed the
    /// connection back.
    mutating func observeFailure(of sql: String, lexicalFeatures: SQLLexicalFeatures) {
        let statements = SQLStatementSplitting.statements(in: sql, lexicalFeatures: lexicalFeatures)
        guard statements.count == 1, let failed = statements.first else { return }
        let refusedLock = Self.executableBodies(of: failed).readings.allSatisfy { body in
            Self.collapsedHead(of: body.uppercased()).hasPrefix("LOCK TABLE")
        }
        guard refusedLock else { return }
        hasLockedTables = false
    }

    // For a statement observed but never sent: whatever it would have released, the session still holds.
    mutating func keepHolding(_ earlier: MySQLSessionFootprint) {
        self = holding(earlier)
    }

    /// What the session holds, for a caller deciding whether it may open a transaction of its own.
    ///
    /// The open transaction is the server's own answer, from `observeServerTransaction`. The lock
    /// is not, and it is never read as a transaction: a `START TRANSACTION` would release it, so
    /// the batch must not send one, but there is nothing open for the user to commit.
    func transactionState(isInTransaction: Bool) -> PluginSessionTransactionState {
        if isInTransaction { return .inTransaction }
        return hasLockedTables ? .holdsSessionLocks : .idle
    }

    private mutating func observeTransaction(_ statement: String, lexicalFeatures: SQLLexicalFeatures) {
        switch SQLTransactionTracking.effect(of: statement, lexicalFeatures: lexicalFeatures) {
        case .opens: hasOpenTransaction = true
        case .closes: hasOpenTransaction = false
        case .unchanged: break
        @unknown default: hasOpenTransaction = true
        }
    }

    /// Forgets everything, for a reconnect the driver has decided is safe. Only the statements
    /// that would have blocked it are tracked, so a clean footprint is the whole precondition.
    mutating func reset() {
        self = MySQLSessionFootprint()
    }

    private mutating func observeTemporaryTableNames(_ statement: String) {
        let head = Self.collapsedHead(of: statement.prefix(Self.headLength).uppercased())
        guard head.hasPrefix("CREATE") || head.hasPrefix("RENAME") || head.hasPrefix("ALTER") else { return }
        if let created = MySQLTemporaryTableNames.created(by: statement) {
            // `observeStatement` reads only the head, which misses `CREATE /*!32312 TEMPORARY */ TABLE`.
            hasTemporaryTables = true
            noteTemporaryTableName(created)
        }
        for rename in MySQLTemporaryTableNames.renames(in: statement)
        where temporaryTableNames.contains(where: { $0.caseInsensitiveCompare(rename.from) == .orderedSame }) {
            noteTemporaryTableName(rename.to)
        }
    }

    private mutating func noteTemporaryTableName(_ name: String) {
        guard !temporaryTableNames.contains(name) else { return }
        temporaryTableNames.append(name)
    }

    mutating func holdSessionScope() {
        heldSessionScopes += 1
    }

    /// A scope whose settings could not all be put back leaves the session carrying changed settings, so neither a
    /// replay nor the idle release treats it as clean.
    mutating func releaseSessionScope(isRestored: Bool) {
        heldSessionScopes = max(0, heldSessionScopes - 1)
        if !isRestored {
            hasSessionSettings = true
        }
    }

    mutating func noteUnrestoredSessionSettings() {
        hasSessionSettings = true
    }

    private mutating func observeStatement(_ statement: String) {
        let normalized = statement.uppercased()
        let head = Self.collapsedHead(of: normalized)
        guard !head.isEmpty else { return }

        if head.hasPrefix("CREATE TEMPORARY ") || head.hasPrefix("CREATE OR REPLACE TEMPORARY ") {
            hasTemporaryTables = true
        }
        /// Set, not cleared: a drop names one table and says nothing about the others, and a
        /// session with a temporary table left is still one a reconnect would damage.
        if head.hasPrefix("DROP TEMPORARY ") {
            hasTemporaryTables = true
        }
        if head.hasPrefix("PREPARE ") {
            hasPreparedStatements = true
        }
        if head.hasPrefix("DEALLOCATE ") {
            hasPreparedStatements = true
        }
        if head.hasPrefix("LOCK TABLE") {
            hasLockedTables = true
        }
        /// `FLUSH TABLES WITH READ LOCK` takes a global read lock that is the session's and
        /// nothing else's, and the sessions that hold one are idle by design while a backup
        /// copies files. Measured on MySQL 8.4.11: a writer got error 1205 while it was held, and
        /// the same write went through the moment the holding connection was killed.
        if head.hasPrefix("FLUSH "), Self.isFlushHoldingALock(normalized) {
            hasLockedTables = true
        }
        if head.hasPrefix("UNLOCK TABLES") {
            hasLockedTables = false
        }
        /// Beginning a transaction releases every table a `LOCK TABLES` held. Measured on MySQL
        /// 8.4 with `lock_wait_timeout = 1`: a second session's `INSERT` failed with error 1205
        /// while the lock was held, and went through after the holder ran `BEGIN`. A `COMMIT` does
        /// not release it, which is why only the opening spellings are listed.
        if Self.releasesTableLocks(head) {
            hasLockedTables = false
        }
        /// Set, not cleared, for the same reason a dropped temporary table is: a `HANDLER ... CLOSE`
        /// names one cursor.
        if head.hasPrefix("HANDLER ") {
            hasOpenHandlers = true
        }
        // Not `GET_LOCK(`: the server takes a space, a comment or a backtick before the parenthesis.
        if normalized.contains("GET_LOCK") {
            hasAdvisoryLocks = true
        }
        if normalized.contains("RELEASE_ALL_LOCKS(") {
            hasAdvisoryLocks = false
        }
        if let assignments = Self.assignments(ofSet: head) {
            observeSet(assignments)
        }
        if MySQLUserVariables(in: statement).isAssigned {
            hasUserVariables = true
        }
    }

    /// What MySQL runs when the statement opens with one of its version-gated comments, and the
    /// statement itself otherwise.
    ///
    /// `/*!40101 SET NAMES utf8mb4 */` is executed by any server from 4.1.1, and MariaDB spells
    /// its own `/*M!100301 ... */`. mysqldump writes its whole preamble this way, so a restore run
    /// from the editor sets the character set, the time zone and eight `@OLD_` variables inside
    /// them. `SQLStatementSplitting` leaves them whole rather than reading them as comments,
    /// because only the engine that executes the body can say what it is.
    ///
    /// Whatever follows the comment is kept, so a line that carries a note after it, or a second
    /// version-gated block, is still classified by the first thing the server would run. A server
    /// older than a version after 40101 skips the body, and MySQL reads `/*M!` as a plain comment,
    /// so for those what follows is also read on its own.
    private static func executableBodies(of statement: String) -> (readings: [String], isComplete: Bool) {
        var readings: [String] = []
        var text = statement
        for _ in 0..<maximumReadings {
            let isMariaDBMarker = text.hasPrefix("/*M!")
            guard text.hasPrefix("/*!") || isMariaDBMarker, let close = text.range(of: "*/") else {
                readings.append(text)
                return (readings, true)
            }
            let marked = text[text.index(text.startIndex, offsetBy: 2)..<close.lowerBound]
            let afterMarker = marked.drop(while: { $0 == "M" }).dropFirst()
            let digits = afterMarker.prefix(while: { $0.isASCII && $0.isNumber })
            let version = digits.count >= 5 ? Int(digits.prefix(5)) : nil
            let body = afterMarker
                .drop(while: { $0.isNumber })
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let remainder = text[close.upperBound...].trimmingCharacters(in: .whitespacesAndNewlines)
            // An empty comment runs nothing, so the statement is whatever follows it.
            guard !body.isEmpty else {
                text = remainder
                continue
            }
            readings.append(remainder.isEmpty ? body : "\(body) \(remainder)")
            guard isMariaDBMarker || (version ?? 0) > 40_101 else { return (readings, true) }
            text = remainder
        }
        return (readings + [text], false)
    }

    // Past this many comments the statement counts as opaque, so the work stays linear in its length.
    private static let maximumReadings = 32

    /// The statement's opening words with each run of whitespace collapsed, which is what the
    /// prefix checks match against: `CREATE TEMPORARY\nTABLE` is the same statement as
    /// `CREATE TEMPORARY TABLE`, and reading the first one as neither left a session holding a
    /// temporary table that the idle release then dropped. Only the head is normalised, because
    /// `observe` runs on every statement and a dump's `INSERT` can be megabytes long.
    private static func collapsedHead(of normalized: String) -> String {
        normalized
            .prefix(headLength)
            .split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ")
    }

    private static let headLength = 64

    /// The two spellings that begin a transaction, read exactly rather than through
    /// `SQLTransactionTracking`, whose `.opens` also matches `START REPLICA` and `START SLAVE`.
    /// Those hold no transaction and release no lock, and a flag cleared by one of them would leave
    /// the session holding a lock nothing knows about.
    private static func releasesTableLocks(_ head: String) -> Bool {
        if head.hasPrefix("START TRANSACTION") { return true }
        guard head.hasPrefix("BEGIN") else { return false }
        return head == "BEGIN" || head.hasPrefix("BEGIN WORK")
    }

    /// A `FLUSH` names its tables before the clause that matters, and a list of them runs past
    /// the head, so this one reads the whole statement. No `FLUSH` is long enough for that to
    /// cost anything.
    private static func isFlushHoldingALock(_ normalized: String) -> Bool {
        let collapsed = normalized.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
        return collapsed.contains(" WITH READ LOCK") || collapsed.contains(" FOR EXPORT")
    }

    /// `SET` covers three different things: a user variable (`SET @x = 1`), a session setting
    /// (`SET SESSION sql_mode = ...`, the bare `SET sql_mode = ...` that means the same, and
    /// `SET NAMES` and `SET CHARACTER SET` under another spelling), and a global one, which
    /// outlives the connection and so is not the session's to lose.
    private mutating func observeSet(_ body: String) {
        guard !body.hasPrefix("@@GLOBAL."), !body.hasPrefix("GLOBAL ") else { return }
        /// `SET PASSWORD` writes the grant tables, not the session, so it survives a reconnect. It
        /// read as a session setting, which held the connection with the wrong reason and turned
        /// off replay until the next reconnect.
        guard !Self.assignsAccountPassword(body) else { return }
        /// `@@` is a system variable under another spelling, not a user variable: reporting
        /// `SET @@SESSION.sql_mode` as "session variables set" blocks the release for the right
        /// reason and tells the user the wrong one.
        if body.hasPrefix("@"), !body.hasPrefix("@@") {
            hasUserVariables = true
        } else {
            hasSessionSettings = true
        }
    }

    // `SET@@sql_mode = ''` and `SET/**/sql_mode = ''` are the same statement as the one with a space.
    private static func assignments(ofSet head: String) -> String? {
        guard head.hasPrefix("SET"), let next = head.dropFirst(3).first,
              !next.isLetter, !next.isNumber, next != "_", next != "$"
        else { return nil }
        return head.dropFirst(3).trimmingCharacters(in: .whitespaces)
    }

    /// `SET PASSWORD` and `SET PASSWORD FOR ...`, and not `SET password_history = 3`, which is an
    /// ordinary session setting whose name starts the same way.
    private static func assignsAccountPassword(_ body: String) -> Bool {
        guard body.hasPrefix("PASSWORD") else { return false }
        let rest = body.dropFirst("PASSWORD".count)
        guard let next = rest.first else { return false }
        return next.isWhitespace || next == "="
    }
}

// The `@name` a statement reads or sets, for what the session holds and for what a replay would read back as NULL.
// On bytes, because a dump's `INSERT` can be megabytes long.
nonisolated struct MySQLUserVariables: Equatable {
    private(set) var isNamed = false
    private(set) var isAssigned = false

    init(in statement: String) {
        var text = statement
        self = text.withUTF8 { bytes in
            guard bytes.contains(UInt8(ascii: "@")) else { return Self() }
            var found = MySQLUserVariableScan(bytes: bytes, escapesInSingle: true, escapesInDouble: true).variables()
            guard bytes.contains(UInt8(ascii: "\\")) else { return found }
            // NO_BACKSLASH_ESCAPES, then ANSI_QUOTES, which MySQL reports nowhere.
            for escapesInSingle in [false, true] {
                let other = MySQLUserVariableScan(bytes: bytes, escapesInSingle: escapesInSingle, escapesInDouble: false)
                    .variables()
                found.isNamed = found.isNamed || other.isNamed
                found.isAssigned = found.isAssigned || other.isAssigned
            }
            return found
        }
    }

    fileprivate static let unreadable = Self(isNamed: true, isAssigned: true)

    fileprivate init(isNamed: Bool = false, isAssigned: Bool = false) {
        self.isNamed = isNamed
        self.isAssigned = isAssigned
    }
}

nonisolated private struct MySQLUserVariableScan {
    let bytes: UnsafeBufferPointer<UInt8>
    let escapesInSingle: Bool
    let escapesInDouble: Bool

    private enum Token {
        case keywordBeforeTarget
        case variable
        case other
    }

    func variables() -> MySQLUserVariables {
        var isNamed = false
        var isAssigned = false
        var previous = Token.other
        var headAssigns: Bool?
        var gateDepth = 0
        var index = 0

        while index < bytes.count {
            let byte = bytes[index]
            if Self.isBlank(byte) {
                index += 1
            } else if let body = gateBody(at: index) {
                gateDepth += 1
                index = body
            } else if gateDepth > 0, closesComment(at: index) {
                gateDepth -= 1
                index += 2
            } else if let end = commentEnd(at: index) {
                guard gateDepth == 0 || !closesGate(within: index..<end) else { return .unreadable }
                index = end
            } else if let end = quotedEnd(at: index) {
                guard gateDepth == 0 || !closesGate(within: index..<end) else { return .unreadable }
                previous = .other
                index = end
            } else if byte == UInt8(ascii: "@") {
                if self[index + 1] == UInt8(ascii: "@") {
                    previous = .other
                    index += 2
                } else {
                    isNamed = true
                    isAssigned = isAssigned || previous == .keywordBeforeTarget || headAssigns == true
                    previous = .variable
                    index = nameEnd(from: index + 1)
                }
            } else if byte == UInt8(ascii: ":"), self[index + 1] == UInt8(ascii: "=") {
                isAssigned = isAssigned || previous == .variable
                previous = .other
                index += 2
            } else if Self.isWordByte(byte) {
                let word = index..<wordEnd(from: index)
                previous = spells("INTO", word) || spells("SET", word) ? .keywordBeforeTarget : .other
                // `LOAD DATA ... (@a)` and `GET DIAGNOSTICS @a = ROW_COUNT` set one with no keyword beside it.
                headAssigns = headAssigns ?? (spells("LOAD", word) || spells("GET", word))
                index = word.upperBound
            } else {
                previous = .other
                index += 1
            }
        }
        // The server refuses a statement whose version-gated comment never closes.
        return gateDepth == 0 ? MySQLUserVariables(isNamed: isNamed, isAssigned: isAssigned) : MySQLUserVariables()
    }

    private subscript(_ index: Int) -> UInt8? {
        index < bytes.count ? bytes[index] : nil
    }

    private static func isBlank(_ byte: UInt8) -> Bool {
        byte == 0x20 || (0x09...0x0D).contains(byte)
    }

    private static func isDigit(_ byte: UInt8) -> Bool {
        (0x30...0x39).contains(byte)
    }

    private static func isWordByte(_ byte: UInt8) -> Bool {
        isDigit(byte) || (0x41...0x5A).contains(byte) || (0x61...0x7A).contains(byte)
            || byte == UInt8(ascii: "_") || byte == UInt8(ascii: "$") || byte >= 0x80
    }

    private func wordEnd(from start: Int) -> Int {
        var index = start
        while let byte = self[index], Self.isWordByte(byte) { index += 1 }
        return index
    }

    private func spells(_ keyword: StaticString, _ word: Range<Int>) -> Bool {
        guard word.count == keyword.utf8CodeUnitCount else { return false }
        return zip(word, UnsafeBufferPointer(start: keyword.utf8Start, count: word.count)).allSatisfy { index, letter in
            bytes[index] & 0xDF == letter
        }
    }

    // A server that skips the gated comment closes it at the first `*/`, quoted or not, and reads on from there.
    private func closesGate(within range: Range<Int>) -> Bool {
        range.contains(where: closesComment)
    }

    private func opensComment(at index: Int) -> Bool {
        bytes[index] == UInt8(ascii: "/") && self[index + 1] == UInt8(ascii: "*")
    }

    private func closesComment(at index: Int) -> Bool {
        bytes[index] == UInt8(ascii: "*") && self[index + 1] == UInt8(ascii: "/")
    }

    // Past `/*!80000` on both servers and `/*M!100100` on MariaDB.
    private func gateBody(at index: Int) -> Int? {
        guard opensComment(at: index) else { return nil }
        var end = self[index + 2] == UInt8(ascii: "M") ? index + 3 : index + 2
        guard self[end] == UInt8(ascii: "!") else { return nil }
        end += 1
        while let byte = self[end], Self.isDigit(byte) { end += 1 }
        return end
    }

    private func commentEnd(at start: Int) -> Int? {
        if opensComment(at: start) {
            var index = start + 2
            while index < bytes.count, !closesComment(at: index) { index += 1 }
            return min(index + 2, bytes.count)
        }
        // `--` opens a comment only before whitespace or a control character.
        guard bytes[start] == UInt8(ascii: "#")
            || bytes[start] == UInt8(ascii: "-") && self[start + 1] == UInt8(ascii: "-") && (self[start + 2] ?? 0) <= 0x20
        else { return nil }
        var index = start
        while let byte = self[index], byte != UInt8(ascii: "\n") { index += 1 }
        return index
    }

    private func quotedEnd(at start: Int) -> Int? {
        guard let quote = self[start] else { return nil }
        let escapes: Bool
        switch quote {
        case UInt8(ascii: "'"): escapes = escapesInSingle
        case UInt8(ascii: "\""): escapes = escapesInDouble
        case UInt8(ascii: "`"): escapes = false
        default: return nil
        }
        var index = start + 1
        while index < bytes.count {
            if escapes, bytes[index] == UInt8(ascii: "\\") {
                index += 2
            } else if bytes[index] != quote {
                index += 1
            } else if self[index + 1] == quote {
                index += 2
            } else {
                return index + 1
            }
        }
        return bytes.count
    }

    private func nameEnd(from start: Int) -> Int {
        if let end = quotedEnd(at: start) { return end }
        var index = start
        while let byte = self[index], Self.isWordByte(byte) || byte == UInt8(ascii: ".") { index += 1 }
        return index
    }
}
