package app.tablepro.interop

import app.tablepro.ffi.CoreException
import app.tablepro.ffi.ErrorInfo

/**
 * A call the core refused or could not finish. The app words it by [ErrorInfo.code]; the message is English for the
 * log only, and [ErrorInfo.server] is what the server said.
 */
public class TableProException(
    public val info: ErrorInfo,
) : Exception("${info.code}: ${info.message}") {
    public val code: String get() = info.code

    public companion object {
        /** The code of a call that ended because a question was dismissed, or its connection closed by someone else. */
        public const val CANCELLED: String = "cancelled"

        public fun cancelled(): TableProException = TableProException(cancelledInfo)
    }
}

internal inline fun <T> translated(call: () -> T): T =
    try {
        call()
    } catch (error: CoreException) {
        throw error.translated()
    }

internal fun CoreException.translated(): TableProException =
    when (this) {
        is CoreException.Failed -> TableProException(info)
        is CoreException.Cancelled -> TableProException.cancelled()
    }

private val cancelledInfo =
    ErrorInfo(
        code = TableProException.CANCELLED,
        codes = listOf(TableProException.CANCELLED),
        message = "the call was cancelled",
        server = null,
        path = null,
        secret = null,
        hostKey = null,
        tlsFailure = null,
    )
