package app.tablepro.model.query

import app.tablepro.ffi.ScriptBatch
import app.tablepro.ffi.ScriptEntryInfo
import app.tablepro.ffi.ScriptPlanInfo
import app.tablepro.ffi.ScriptRunEvent
import app.tablepro.ffi.SessionLoss
import app.tablepro.ffi.VerdictTag
import kotlin.time.Duration.Companion.milliseconds

/** Turns what the core says of a run into [QueryResults]. [offset] is where the text that ran starts in the query. */
internal class ScriptReader(
    private val rows: RunRows,
    private val plan: ScriptPlanInfo,
    offset: Int,
    run: Int = 0,
) {
    private val statements = plan.batches.map { QueryStatement(it.batch.text, offset + it.start.toInt()) }

    var results = QueryResults(run, statements)
        private set

    suspend fun read(batch: ScriptRunEvent.Batch) {
        val index = batch.batchIndex.toInt()
        val entries =
            batch.entries
                // A statement that was stopped may leave a set it never put a row in.
                .filterNot { it is ScriptEntryInfo.ResultSet && it.isEmpty && batch.verdict != VerdictTag.COMPLETED }
                .mapNotNull { it.toEntry(statements[index], plan.batches[index].batch) }
        results =
            results.copy(
                entries = results.entries + entries,
                ended = index + 1,
                elapsed = results.elapsed + batch.elapsedMs.toLong().milliseconds,
            )
    }

    fun finish() {
        results = results.copy(isFinished = true)
    }

    private suspend fun ScriptEntryInfo.toEntry(
        statement: QueryStatement,
        sent: ScriptBatch,
    ): QueryEntry? =
        when (this) {
            is ScriptEntryInfo.ResultSet -> {
                rows.open(setIndex.toInt())?.let { rows ->
                    QueryEntry.Rows(statement, rows, retained.toLong(), totalRows?.toLong(), truncation.toCut())
                }
            }

            is ScriptEntryInfo.Command -> {
                QueryEntry.Done(statement, rowsAffected?.toLong())
            }

            is ScriptEntryInfo.Notice -> {
                QueryEntry.Message(statement, severity, message)
            }

            is ScriptEntryInfo.NoticeLimitReached -> {
                QueryEntry.MessagesCut(statement, retained.toLong())
            }

            is ScriptEntryInfo.Failed -> {
                QueryEntry.Failed(
                    statement,
                    info,
                    errorChar?.let { sent.place(it)?.plus(statement.start) },
                    SessionLoss(inTransaction, sessionState).takeIf { lost },
                    outcomeUnknown,
                )
            }

            is ScriptEntryInfo.TimedOut -> {
                QueryEntry.TimedOut(statement, serverCancelled)
            }

            ScriptEntryInfo.Cancelled -> {
                QueryEntry.Stopped(statement)
            }
        }

    private val ScriptEntryInfo.ResultSet.isEmpty get() = retained == 0uL
}

/** The core counts in code points of the whole text, and Kotlin in UTF-16 units. */
private fun ScriptBatch.place(errorChar: ULong): Int? {
    val into = errorChar.toLong() - errorBase.toLong()
    if (into < 0 || into > text.codePointCount(0, text.length)) return null
    return text.offsetByCodePoints(0, into.toInt())
}
