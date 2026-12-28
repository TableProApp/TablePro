package app.tablepro.model.browse

import app.tablepro.ffi.PlannedStatement
import app.tablepro.ffi.RowSaveOutcome
import app.tablepro.ffi.SaveGate
import app.tablepro.interop.ResultSet
import app.tablepro.interop.TableEditor
import app.tablepro.interop.TableProException
import app.tablepro.model.background.RunningWrite
import app.tablepro.model.background.RunningWrites
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

/** Where a change to a table's rows is on its way to the server. */
public sealed interface SaveStep {
    public data class Asking(
        /** How many rows go. A delete is asked about at every level of Safe Mode. */
        public val deletes: Int,
        /** What will run, when Safe Mode asks before every write. Empty when it does not. */
        public val statements: List<PlannedStatement>,
    ) : SaveStep

    /** A save before this one may have gone through, and another could write the row twice. */
    public data object AskingAgain : SaveStep

    public data object Saving : SaveStep

    /** The person stopped it, and nothing was written. */
    public data object Stopped : SaveStep

    /** Nothing was written. */
    public data class Failed(
        public val error: TableProException,
    ) : SaveStep

    /** The row could not be read again, so it is as unknown as before whether it was saved. */
    public data class NotChecked(
        public val error: TableProException,
    ) : SaveStep

    /** It may have been written, in part or in full. Saving again could write it twice. */
    public data class Unknown(
        public val error: TableProException,
    ) : SaveStep
}

/** Where a save is that ended before anything was sent. Null when the person ended it, which there is nothing to say of. */
internal fun TableProException.beforeSaving(): SaveStep? = SaveStep.Failed(this).takeUnless { isCancelled }

/** What to do with the changes [this] has: null to save them at once. */
internal suspend fun TableEditor.question(): SaveStep? {
    val preview = preview()
    val asks = preview.gate == SaveGate.CONFIRM
    if (preview.deletes == 0uL && !asks) return null
    return SaveStep.Asking(preview.deletes.toInt(), if (asks) preview.statements else emptyList())
}

/** Saves rows on the process's time: a window that closes meanwhile does not leave the server with half an answer. */
@Singleton
public class RowSaves
    @Inject
    constructor(
        private val process: CoroutineScope,
        private val writes: RunningWrites,
        private val changes: TableChanges,
    ) {
        internal fun of(table: TableAddress?): RowSave? = table?.let { RowSave(it, process, writes, changes) }
    }

/** One save of [table] at a time, which can be stopped and still says how it ended. */
internal class RowSave(
    private val table: TableAddress,
    private val process: CoroutineScope,
    private val writes: RunningWrites,
    private val changes: TableChanges,
) {
    private var sending: Job? = null

    suspend fun save(
        editor: TableEditor,
        rows: ResultSet,
    ): Result {
        var result: Result = Result.NotSent
        // A job of its own, so stopping it leaves its caller to say how it ended.
        val job =
            process.launch {
                writes.during(RunningWrite(RunningWrite.Kind.Rows, table.connectionId) { stop() }) {
                    result =
                        try {
                            editor.save(rows, confirmed = true).toResult()
                        } catch (error: TableProException) {
                            error.toResult()
                        }
                    if (result.mayHaveWritten) changes.tell(table)
                }
            }
        sending = job
        try {
            job.join()
        } finally {
            sending = null
        }
        return result
    }

    /** False when nothing is being sent. Otherwise [save] still returns how it ended. */
    fun stop(): Boolean {
        val job = sending ?: return false
        job.cancel()
        return true
    }

    sealed interface Result {
        data object Saved : Result

        data object NotSent : Result

        data class Stopped(
            val step: SaveStep,
        ) : Result

        val mayHaveWritten: Boolean get() = this == Saved || (this as? Stopped)?.step is SaveStep.Unknown
    }

    private fun RowSaveOutcome.toResult() =
        when (this) {
            is RowSaveOutcome.Saved -> Result.Saved
            is RowSaveOutcome.RolledBack -> TableProException(error).toResult()
            is RowSaveOutcome.Unknown -> Result.Stopped(SaveStep.Unknown(TableProException(error)))
        }

    /** For an error that left nothing in the table. */
    private fun TableProException.toResult() =
        Result.Stopped(if (isCancelled) SaveStep.Stopped else SaveStep.Failed(this))
}
