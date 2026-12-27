package app.tablepro.interop

import app.tablepro.ffi.CancelToken
import app.tablepro.ffi.CoreException
import app.tablepro.ffi.ErrorInfo
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.supervisorScope
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.time.Duration.Companion.milliseconds

class CoreCallTest {
    @Test
    fun `cancelling the caller cancels the token and still returns what the core did`() =
        runBlocking<Unit> {
            val started = CompletableDeferred<CancelToken>()
            var answer: String? = null
            val caller =
                launch(Dispatchers.Default) {
                    answer =
                        coreCall { token ->
                            started.complete(token)
                            while (!token.isCancelled()) delay(1.milliseconds)
                            delay(20.milliseconds)
                            "saved"
                        }
                }
            started.await()
            caller.cancelAndJoin()

            assertEquals("saved", answer)
        }

    @Test
    fun `a call that ends well is not cancelled, and its token is freed with it`() =
        runBlocking<Unit> {
            var cancels = 0

            assertEquals("saved", untilAnswered({ cancels += 1 }) { "saved" })

            assertEquals(0, cancels)
            assertTrue(coreCall { token -> token }.uniffiIsDestroyed)
        }

    @Test
    fun `a call that fails under a cancel ends the coroutine as cancelled`() =
        runBlocking<Unit> {
            val started = CompletableDeferred<Unit>()
            var thrown: Throwable? = null
            val caller =
                launch(Dispatchers.Default) {
                    try {
                        coreCall { token ->
                            started.complete(Unit)
                            while (!token.isCancelled()) delay(1.milliseconds)
                            throw CoreException.Failed(error("driver.connection_lost"))
                        }
                    } catch (error: Throwable) {
                        thrown = error
                        throw error
                    }
                }
            started.await()
            caller.cancelAndJoin()

            assertTrue("$thrown", thrown is CancellationException)
        }

    @Test
    fun `a failed call throws the core's code`() {
        val error =
            assertThrows(TableProException::class.java) {
                runBlocking { coreCall<Unit> { throw CoreException.Failed(error("driver.timeout")) } }
            }

        assertEquals("driver.timeout", error.code)
    }

    @Test
    fun `a cancel the caller did not ask for is an error, so the coroutine does not end in silence`() {
        val error =
            assertThrows(TableProException::class.java) {
                runBlocking { coreCall<Unit> { throw CoreException.Cancelled() } }
            }

        assertEquals(TableProException.CANCELLED, error.code)
    }

    @Test
    fun `what opens for a caller that left is closed`() =
        runBlocking<Unit> {
            val opened = CancelToken()
            val started = CompletableDeferred<Unit>()
            var received: CancelToken? = null
            supervisorScope {
                val caller: Job =
                    launch(Dispatchers.Default) {
                        received =
                            coreOpen { token ->
                                started.complete(Unit)
                                while (!token.isCancelled()) delay(1.milliseconds)
                                opened
                            }
                    }
                started.await()
                caller.cancelAndJoin()
            }

            assertNull(received)
            assertTrue(opened.uniffiIsDestroyed)
        }

    private fun error(code: String) =
        ErrorInfo(
            code = code,
            codes = listOf(code),
            message = "",
            server = null,
            path = null,
            secret = null,
            hostKey = null,
            tlsFailure = null,
        )
}
