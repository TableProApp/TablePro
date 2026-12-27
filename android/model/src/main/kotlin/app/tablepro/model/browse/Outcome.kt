package app.tablepro.model.browse

import app.tablepro.ffi.RunOutcome
import app.tablepro.interop.TableProException

/** Why a page has no rows, or not all of them. Null when it was read to its end. */
internal fun RunOutcome.error(): TableProException? =
    when (this) {
        is RunOutcome.Completed -> null
        is RunOutcome.Failed -> TableProException(info)
        is RunOutcome.TimedOut -> TableProException.timedOut()
        RunOutcome.Cancelled -> TableProException.cancelled()
    }
