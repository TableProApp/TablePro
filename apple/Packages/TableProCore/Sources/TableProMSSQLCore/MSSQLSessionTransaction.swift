import Foundation

/// What the session has open, from one round trip.
///
/// `@@TRANCOUNT` counts open transactions, explicit and implicit alike. `XACT_STATE()` answers -1 for one that can no
/// longer be committed, which is what a batch-aborting error leaves behind, and telling the user to commit that one
/// silently discards their work.
///
/// `SET IMPLICIT_TRANSACTIONS ON` alone is not a transaction. Measured on Azure SQL Edge: with the option on and
/// nothing run since, `SELECT @@TRANCOUNT, @@OPTIONS & 2` answered `0 2` and asking again still answered 0, so nothing
/// is pending and a caller's own transaction commits only its own statements. The first statement after that makes
/// `@@TRANCOUNT` 1.
public enum MSSQLSessionTransaction {
    /// Asked after the user's own batches, so it must not change what the next one reads. A bare `SELECT` sets
    /// `@@ROWCOUNT` to 1, which a later `SELECT @@ROWCOUNT` or `IF @@ROWCOUNT = 0` would then see; an `EXECUTE`
    /// leaves the previous `@@ROWCOUNT` in place (Transact-SQL reference, @@ROWCOUNT).
    public static let probe = "EXEC sp_executesql N'SELECT @@TRANCOUNT, XACT_STATE()'"

    /// Opens exactly one transaction. Under `SET IMPLICIT_TRANSACTIONS ON` a `BEGIN TRANSACTION` with none open is one
    /// of the statements that start one first, so it opens two: measured on SQL Server 2022, `@@TRANCOUNT` read 2 after
    /// it and 1 after one `COMMIT`, which left the outer one open with the rows in it. The inner level is committed
    /// right away, which only lowers the count; inside a transaction already open it nests as before.
    public static let begin =
        "DECLARE @tablepro_open int = @@TRANCOUNT; BEGIN TRANSACTION; IF @tablepro_open = 0 AND @@TRANCOUNT > 1 COMMIT TRANSACTION"

    public enum State: Sendable, Equatable {
        case idle
        case open
        case uncommittable
    }

    public static func state(tranCount: String?, transactionState: String?) -> State? {
        guard let count = tranCount.flatMap(integer) else { return nil }
        if transactionState.flatMap(integer) == uncommittableXactState { return .uncommittable }
        return count > 0 ? .open : .idle
    }

    private static let uncommittableXactState = -1

    private static func integer(_ text: String) -> Int? {
        Int(text.trimmingCharacters(in: .whitespaces))
    }
}
