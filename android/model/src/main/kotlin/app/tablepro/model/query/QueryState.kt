package app.tablepro.model.query

import app.tablepro.ffi.ErrorInfo
import app.tablepro.ffi.SessionLoss
import app.tablepro.ffi.TransactionStateTag
import app.tablepro.ffi.TruncationTag
import app.tablepro.interop.TableProException
import kotlin.time.Duration
import kotlin.time.TimeMark

/** Where a query stands. The text is not here: the text field has it, and the core's draft. */
public data class QueryState(
    /** Null while nothing runs. */
    public val running: QueryProgress? = null,
    /** What the last run gave. It stays until another one has something to show. */
    public val results: QueryResults? = null,
    /** Why the last run could not start. */
    public val failure: TableProException? = null,
    /** What went with a connection that was lost since the last run. */
    public val lost: SessionLoss? = null,
    public val transaction: TransactionState = TransactionState.None,
    /** Why the transaction did not end the way the person asked: [TransactionEnd.Refused] or [TransactionEnd.Lost]. */
    public val notEnded: TransactionEnd? = null,
    /** The database the next statement runs in, once the query has a connection. */
    public val database: String? = null,
)

public data class QueryProgress(
    public val startedAt: TimeMark,
    public val isStopping: Boolean = false,
)

public enum class TransactionState {
    None,
    Open,

    /** A statement in it failed, so all that is left is to roll it back. */
    Failed,
}

/** One statement as it was sent, and where it is in the query's text. */
public data class QueryStatement(
    public val text: String,
    public val start: Int,
)

/** What a run gave so far, in the order it came. */
public data class QueryResults(
    /** Tells this run of the query from the others since the app started. */
    public val run: Int,
    public val statements: List<QueryStatement>,
    public val entries: List<QueryEntry> = emptyList(),
    /** How many statements ended, whichever way. */
    public val ended: Int = 0,
    /** The time the server took for them. */
    public val elapsed: Duration = Duration.ZERO,
    public val isFinished: Boolean = false,
) {
    public val rows: List<QueryEntry.Rows> get() = entries.filterIsInstance<QueryEntry.Rows>()

    public val failure: QueryEntry? get() = entries.find { it is QueryEntry.Failed || it is QueryEntry.TimedOut }

    /** Which statement [failure] is about, counted from 1. */
    public val failedAt: Int get() = failure?.let { statements.indexOf(it.statement) + 1 } ?: 0

    /** The statements after the one that failed or was stopped. They were never sent. */
    public val notRun: Int get() = if (isFinished) statements.size - ended else 0

    public val isStopped: Boolean
        get() = isFinished && failure == null && (notRun > 0 || entries.any { it is QueryEntry.Stopped })

    /** The rows all of them changed together. Null when no statement gave a number. */
    public val rowsAffected: Long?
        get() =
            entries
                .filterIsInstance<QueryEntry.Done>()
                .mapNotNull { it.rowsAffected }
                .ifEmpty { null }
                ?.sum()
}

public sealed interface QueryEntry {
    public val statement: QueryStatement

    public data class Rows(
        override val statement: QueryStatement,
        public val rows: QueryRows,
        /** How many rows are here. */
        public val count: Long,
        /** How many the statement has, when the server said and not all of them are here. */
        public val total: Long?,
        public val cut: RowsCut?,
    ) : QueryEntry

    /** A statement that gives no rows. */
    public data class Done(
        override val statement: QueryStatement,
        public val rowsAffected: Long?,
    ) : QueryEntry

    /** What the server said meanwhile, in its own words. */
    public data class Message(
        override val statement: QueryStatement,
        public val severity: String,
        public val text: String,
    ) : QueryEntry

    public data class MessagesCut(
        override val statement: QueryStatement,
        public val kept: Long,
    ) : QueryEntry

    public data class Failed(
        override val statement: QueryStatement,
        public val error: ErrorInfo,
        /** Where in the query's text the server says it is wrong. */
        public val place: Int?,
        /** The connection went with it, and this is what it held. */
        public val lost: SessionLoss?,
        /** It went before the server answered, which may have done what it was sent. */
        public val isUnknown: Boolean = false,
    ) : QueryEntry

    public data class TimedOut(
        override val statement: QueryStatement,
        /** False when the server never said it stopped, so it may still be running it. */
        public val hasEnded: Boolean = true,
    ) : QueryEntry

    public data class Stopped(
        override val statement: QueryStatement,
    ) : QueryEntry
}

/** Why there are more rows than the ones here. */
public enum class RowsCut { Limit, Size }

internal fun TransactionStateTag.toState(before: TransactionState): TransactionState =
    when (this) {
        TransactionStateTag.IDLE -> TransactionState.None
        TransactionStateTag.IN_TRANSACTION -> TransactionState.Open
        TransactionStateTag.FAILED -> TransactionState.Failed
        TransactionStateTag.UNKNOWN -> before
    }

internal fun TruncationTag.toCut(): RowsCut? =
    when (this) {
        TruncationTag.COMPLETE -> null
        TruncationTag.SERVER_STOPPED, TruncationTag.READ_PAST_LIMIT -> RowsCut.Limit
        TruncationTag.BYTE_LIMIT -> RowsCut.Size
    }
