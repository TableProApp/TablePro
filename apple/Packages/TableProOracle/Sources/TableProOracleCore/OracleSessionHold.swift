import Foundation

/// What the plugin found a statement may do beyond its text, by the schema's code catalog.
public struct OracleStatementReach: Sendable, Equatable {
    /// It may call a function, fire a trigger or read a view that moves the schema, so the schema is read back after it.
    public var followsSchema: Bool
    /// It may write rows of a global temporary table that keeps them for the session.
    public var fillsSessionRows: Bool

    public init(followsSchema: Bool = false, fillsSessionRows: Bool = false) {
        self.followsSchema = followsSchema
        self.fillsSessionRows = fillsSessionRows
    }

    public static let none = OracleStatementReach()
}

/// What a session took on that a redial does not put back. A redial restores the schema and `DBMS_OUTPUT`, and nothing
/// else: `ALTER SESSION` settings, `SET ROLE`, package state and the rows of an `ON COMMIT PRESERVE ROWS` temporary table
/// go with the session, and so does a schema the driver could not read back. Only a session that ran plain reads may be
/// replaced without a word; any other is reported lost, so the host reconnects and says what went.
struct OracleSessionHold: Sendable, Equatable {
    private(set) var ranBeyondReads = false
    private(set) var holdsTemporaryRows = false
    private(set) var schemaUnknown = false

    // A query that calls code may set package state, so only a plain one leaves the session as a redial would make it.
    // A query that locks rows opens a transaction the role does not see: the driver never commits a query, so the locks
    // stay with the session until the user ends it.
    mutating func statementRan(_ sql: String, reach: OracleStatementReach) {
        let role = OracleTransactionRole(of: sql)
        if role != .query || reach.followsSchema || reach.fillsSessionRows || Self.mayLockRows(sql) {
            ranBeyondReads = true
        }
        if reach.fillsSessionRows { holdsTemporaryRows = true }
    }

    // Read in comments and literals too: a needless report costs a reconnect, and a missed one drops the user's locks.
    static func mayLockRows(_ sql: String) -> Bool {
        sql.range(of: #"\bFOR\s+UPDATE\b"#, options: [.regularExpression, .caseInsensitive]) != nil
    }

    mutating func schemaRead(_ schema: String?) {
        schemaUnknown = schema == nil
    }

    // The host runs its startup commands again on every session it opens, so rows they wrote are no loss to it. The
    // commands still count as more than reads: a redial here does not run them again.
    mutating func startupCommandsFinished() {
        holdsTemporaryRows = false
    }

    var allowsUnnoticedRedial: Bool {
        !ranBeyondReads && !holdsTemporaryRows && !schemaUnknown
    }
}
