package app.tablepro.model.history

import app.tablepro.ffi.HistoryOutcomeTag

/** How something that ran ended, as the history keeps it. */
public sealed interface RunOutcome {
    public data object Succeeded : RunOutcome

    /** The person stopped it. */
    public data object Stopped : RunOutcome

    public data object TimedOut : RunOutcome

    /** The connection went before the server answered, so what was sent may have been done. */
    public data object Unknown : RunOutcome

    public data class Failed(
        /** In the server's words. */
        public val message: String,
    ) : RunOutcome
}

// The core keeps a text with a failure. These two are no server's words, so they are told apart by a code.
private const val TIMED_OUT = "timeout"
private const val UNKNOWN = "outcome_unknown"

internal fun RunOutcome.toCore(): HistoryOutcomeTag =
    when (this) {
        RunOutcome.Succeeded -> HistoryOutcomeTag.Succeeded
        RunOutcome.Stopped -> HistoryOutcomeTag.Cancelled
        RunOutcome.TimedOut -> HistoryOutcomeTag.Failed(TIMED_OUT)
        RunOutcome.Unknown -> HistoryOutcomeTag.Failed(UNKNOWN)
        is RunOutcome.Failed -> HistoryOutcomeTag.Failed(message)
    }

internal fun HistoryOutcomeTag.toRunOutcome(): RunOutcome =
    when (this) {
        HistoryOutcomeTag.Succeeded -> {
            RunOutcome.Succeeded
        }

        HistoryOutcomeTag.Cancelled -> {
            RunOutcome.Stopped
        }

        is HistoryOutcomeTag.Failed -> {
            when (message) {
                TIMED_OUT -> RunOutcome.TimedOut
                UNKNOWN -> RunOutcome.Unknown
                else -> RunOutcome.Failed(message)
            }
        }
    }
