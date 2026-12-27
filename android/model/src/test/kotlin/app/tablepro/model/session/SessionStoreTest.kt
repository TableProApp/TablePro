package app.tablepro.model.session

import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.LiveSession
import app.tablepro.interop.TableProException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds

@OptIn(ExperimentalCoroutinesApi::class)
class SessionStoreTest {
    private val dialed = mutableListOf<FakeSession>()
    private var refusal: TableProException? = null

    @Test
    fun `callers that come while it connects share one dial`() =
        runTest {
            val store = store()

            val sessions = List(3) { async { store.connect("a") } }
            runCurrent()
            assertSame(SessionState.Connecting, store.state("a").value)

            assertEquals(1, sessions.awaitAll().toSet().size)
            assertSame(dialed.single(), store.connect("a"))
            assertEquals(1, dialed.size)
        }

    @Test
    fun `two connections dial side by side`() =
        runTest {
            val store = store()

            listOf(async { store.connect("a") }, async { store.connect("b") }).awaitAll()

            assertEquals(DIAL.inWholeMilliseconds, testScheduler.currentTime)
            assertEquals(dialed, store.open())
        }

    @Test
    fun `a caller that leaves does not take the dial from the others`() =
        runTest {
            val store = store()
            val first = launch { store.connect("a") }
            val second = async { store.connect("a") }
            runCurrent()

            first.cancelAndJoin()
            val session = second.await()

            assertSame(dialed.single(), session)
        }

    @Test
    fun `a failed dial fails every caller, and the next one dials again`() =
        runTest {
            val store = store()
            val refused = TableProException.cancelled()
            refusal = refused

            val errors = List(2) { async { errorOf { store.connect("a") } } }.awaitAll()

            assertTrue(errors.all { it.code == refused.code })
            assertTrue(store.state("a").value is SessionState.Failed)
            refusal = null
            assertSame(store.connect("a"), store.open().single())
        }

    @Test
    fun `disconnecting gives up a dial, and what it opened is closed`() =
        runTest {
            val store = store()
            val waiting = async { errorOf { store.connect("a") } }
            runCurrent()

            store.disconnect("a")

            assertEquals(TableProException.CANCELLED, waiting.await().code)
            assertSame(SessionState.Closed, store.state("a").value)
            advanceTimeBy(DIAL * 2)
            assertTrue(dialed.all { it.isClosed })
        }

    @Test
    fun `a new dial waits for the one given up`() =
        runTest {
            val store = store(givesUpAfter = 3.seconds)
            launch { errorOf { store.connect("a") } }
            runCurrent()
            store.disconnect("a")

            store.connect("a")

            assertEquals((3.seconds + DIAL).inWholeMilliseconds, testScheduler.currentTime)
        }

    @Test
    fun `the last window to let go closes the connection after the grace period`() =
        runTest {
            val store = store()
            val windows = List(2) { store.hold("a") }
            val session = store.connect("a")

            windows[0].close()
            windows[0].close()
            advanceTimeBy(GRACE * 2)
            assertFalse("the other window still holds it", session.isClosed)

            windows[1].close()
            advanceTimeBy(GRACE - 1.seconds)
            assertFalse(session.isClosed)
            advanceTimeBy(2.seconds)
            assertTrue(session.isClosed)
            assertSame(SessionState.Closed, store.state("a").value)
        }

    @Test
    fun `a window that opens within the grace period keeps the session`() =
        runTest {
            val store = store()
            val window = store.hold("a")
            val session = store.connect("a")
            window.close()
            advanceTimeBy(GRACE - 1.seconds)

            store.hold("a")
            advanceTimeBy(GRACE * 2)

            assertFalse(session.isClosed)
            assertSame(session, store.connect("a"))
        }

    @Test
    fun `disconnecting closes the session for every window, and connecting opens another`() =
        runTest {
            val store = store()
            store.hold("a")
            val session = store.connect("a")

            store.disconnect("a")

            assertTrue(session.isClosed)
            assertNotSame(session, store.connect("a"))
        }

    @Test
    fun `the state follows the connection's health`() =
        runTest {
            val store = store()
            val session = store.connect("a")

            session.reported.value = SessionHealthTag.Reconnecting(2u)
            runCurrent()

            assertEquals(SessionState.Open(session, SessionHealthTag.Reconnecting(2u)), store.state("a").value)
            store.reconnect("a")
            store.reconnect("b")
            assertEquals(1, session.reconnects)
        }

    @Test
    fun `a session that ends on its own is closed and says why`() =
        runTest {
            val store = store()
            val session = store.connect("a")

            session.ending.completeExceptionally(TableProException.cancelled())
            runCurrent()

            assertTrue(session.isClosed)
            assertTrue(store.state("a").value is SessionState.Failed)
            assertNotSame(session, store.connect("a"))
        }

    private fun TestScope.store(givesUpAfter: Duration = Duration.ZERO) =
        SessionStore(backgroundScope, GRACE) {
            try {
                delay(DIAL)
            } catch (error: CancellationException) {
                withContext(NonCancellable) { delay(givesUpAfter) }
                throw error
            }
            refusal?.let { throw it }
            FakeSession().also(dialed::add)
        }

    private fun SessionStore<FakeSession>.open() = buildList { forEachOpen(::add) }

    private suspend fun errorOf(work: suspend () -> Unit): TableProException {
        try {
            work()
        } catch (error: TableProException) {
            return error
        }
        throw AssertionError("it succeeded")
    }

    private companion object {
        val DIAL = 2.seconds
        val GRACE = 5.seconds
    }
}

private class FakeSession : LiveSession {
    val reported = MutableStateFlow<SessionHealthTag>(SessionHealthTag.Online)
    var isClosed = false
    var reconnects = 0

    val ending = CompletableDeferred<Nothing>()

    override val health = merge(reported, flow { emit(ending.await()) })

    override fun reconnect() {
        reconnects += 1
    }

    override suspend fun close() {
        isClosed = true
    }
}
