package app.tablepro.interop

import app.tablepro.ffi.CancelToken
import app.tablepro.ffi.CoreException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Calls the core off the caller's thread, since generated code polls on the thread that awaits it.
 *
 * Cancelling the coroutine cancels the core's token and then waits for the real outcome, so a write that landed is
 * returned as one that landed. A call that failed under a cancel throws `CancellationException`.
 */
internal suspend fun <T> coreCall(call: suspend (CancelToken) -> T): T =
    CancelToken().use { token -> untilAnswered(token::cancel) { call(token) } }

/** A [coreCall] that opens something. A caller cancelled meanwhile never sees it, so it is discarded here. */
internal suspend fun <T : AutoCloseable> coreOpen(
    discard: suspend (T) -> Unit = { it.close() },
    call: suspend (CancelToken) -> T,
): T {
    val opened = coreCall(call)
    if (!currentCoroutineContext().isActive) {
        withContext(NonCancellable) { discard(opened) }
        currentCoroutineContext().ensureActive()
    }
    return opened
}

internal suspend fun <T> untilAnswered(
    cancel: () -> Unit,
    call: suspend () -> T,
): T {
    val context = currentCoroutineContext()
    context.ensureActive()
    return withContext(NonCancellable) {
        var answered = false
        val watcher =
            CoroutineScope(context).launch(Dispatchers.Unconfined, CoroutineStart.UNDISPATCHED) {
                try {
                    awaitCancellation()
                } finally {
                    if (!answered) cancel()
                }
            }
        try {
            // Inside NonCancellable, or the way back to the caller's dispatcher would drop the answer.
            withContext(Dispatchers.Default) { call() }
        } catch (error: CoreException) {
            context.ensureActive()
            throw error.translated()
        } finally {
            answered = true
            watcher.cancelAndJoin()
        }
    }
}
