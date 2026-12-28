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

        public fun cancelled(): TableProException = of(CANCELLED, "the call was cancelled")

        /** What the core says of a statement that ran past the connection's limit, for a run that ends with it. */
        public fun timedOut(): TableProException = of("driver.timeout", "the statement ran past its deadline")

        /** What the core says of a session that was closed, for the calls that no longer reach it. */
        internal fun sessionClosed(): TableProException = of("ffi.session_closed", "the session was closed")

        private fun of(
            code: String,
            message: String,
        ) = TableProException(
            ErrorInfo(
                code = code,
                codes = listOf(code),
                message = message,
                server = null,
                path = null,
                secret = null,
                hostKey = null,
                tlsFailure = null,
            ),
        )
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
