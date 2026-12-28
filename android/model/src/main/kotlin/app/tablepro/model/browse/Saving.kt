package app.tablepro.model.browse

import app.tablepro.ffi.PlannedStatement
import app.tablepro.ffi.RowSaveOutcome
import app.tablepro.ffi.SaveGate
import app.tablepro.interop.ResultSet
import app.tablepro.interop.TableEditor
import app.tablepro.interop.TableProException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Where a change to a table's rows is on its way to the server. */
public sealed interface SaveStep {
    public data class Asking(
        /** How many rows go. A delete is asked about at every level of Safe Mode. */
        public val deletes: Int,
        /** What will run, when Safe Mode asks before every write. Empty when it does not. */
        public val statements: List<PlannedStatement>,
    ) : SaveStep

    public data object Saving : SaveStep

    /** Nothing was written. */
    public data class Failed(
        public val error: TableProException,
    ) : SaveStep

    /** It may have been written, in part or in full. Saving again could write it twice. */
    public data class Unknown(
        public val error: TableProException,
    ) : SaveStep
}

/** What to do with the changes [this] has: null to save them at once. */
internal fun TableEditor.question(): SaveStep? {
    val preview = preview()
    val asks = preview.gate == SaveGate.CONFIRM
    if (preview.deletes == 0uL && !asks) return null
    return SaveStep.Asking(preview.deletes.toInt(), if (asks) preview.statements else emptyList())
}

/** One save at a time, which can be stopped and still says how it ended. */
internal class RowSave(
    private val scope: CoroutineScope,
) {
    private var sending: Job? = null

    suspend fun save(
        editor: TableEditor,
        rows: ResultSet,
    ): Result {
        var result: Result = Result.NotSent
        // A job of its own, so stopping it leaves its caller to say how it ended.
        val job =
            scope.launch {
                result =
                    try {
                        editor.save(rows, confirmed = true).toResult()
                    } catch (error: TableProException) {
                        Result.Stopped(SaveStep.Failed(error))
                    }
            }
        sending = job
        job.join()
        return result
    }

    fun stop() {
        sending?.cancel()
    }

    sealed interface Result {
        data object Saved : Result

        data object NotSent : Result

        data class Stopped(
            val step: SaveStep,
        ) : Result
    }

    private fun RowSaveOutcome.toResult() =
        when (this) {
            is RowSaveOutcome.Saved -> Result.Saved
            is RowSaveOutcome.RolledBack -> Result.Stopped(SaveStep.Failed(TableProException(error)))
            is RowSaveOutcome.Unknown -> Result.Stopped(SaveStep.Unknown(TableProException(error)))
        }
}
