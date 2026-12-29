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
import kotlinx.coroutines.flow.onCompletion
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
import kotlin.time.Duration.Companion.milliseconds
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
    fun `disconnecting gives up a dial, and what it still opened is closed`() =
        runTest {
            val store = SessionStore(backgroundScope, GRACE) { _, _ -> withContext(NonCancellable) { open() } }
            val waiting = async { errorOf { store.connect("a") } }
            runCurrent()

            store.disconnect("a")

            assertTrue(waiting.await().isCancelled)
            advanceTimeBy(DIAL * 2)
            assertTrue(dialed.single().isClosed)
            assertSame(SessionState.Closed, store.state("a").value)
        }

    @Test
    fun `a dial that fails after it was given up does not show its error`() =
        runTest {
            refusal = TableProException.cancelled()
            val store = SessionStore(backgroundScope, GRACE) { _, _ -> withContext(NonCancellable) { open() } }
            launch { errorOf { store.connect("a") } }
            runCurrent()

            store.disconnect("a")
            advanceTimeBy(DIAL * 2)

            assertSame(SessionState.Closed, store.state("a").value)
        }

    @Test
    fun `work from before a disconnect does not dial again`() =
        runTest {
            val store = store()
            store.connect("a")
            val before = store.disconnects("a")
            store.disconnect("a")

            assertTrue(errorOf { store.connect("a", since = before) }.isCancelled)

            assertEquals(1, dialed.size)
            assertSame(SessionState.Closed, store.state("a").value)
            store.connect("a", since = store.disconnects("a"))
            assertEquals(2, dialed.size)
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
    fun `a window that opens while the session closes does not leave it open unseen`() =
        runTest {
            val store = store()
            val window = store.hold("a")
            val session = store.connect("a")
            session.letsGoAfter = 1.seconds
            window.close()
            advanceTimeBy(GRACE + 500.milliseconds)
            assertSame(SessionState.Closed, store.state("a").value)

            store.hold("a")
            val next = store.connect("a")

            advanceTimeBy(1.seconds)
            assertTrue(session.isClosed)
            assertFalse(next.isClosed)
        }

    @Test
    fun `another database of a connection has a session of its own, and disconnecting closes both`() =
        runTest {
            val store = store()
            val first = store.connect("a")
            val second = store.connect("a", database = "archive")

            assertNotSame(first, second)
            assertSame(second, store.connect("a", database = "archive"))

            store.disconnect("a")

            assertTrue(first.isClosed && second.isClosed)
            assertSame(SessionState.Closed, store.state("a", database = "archive").value)
        }

    @Test
    fun `a database nobody looks at any more closes while the connection stays`() =
        runTest {
            val store = store()
            store.hold("a")
            val first = store.connect("a")
            val archive = store.hold("a", database = "archive")
            val second = store.connect("a", database = "archive")

            archive.close()
            advanceTimeBy(GRACE * 2)

            assertTrue(second.isClosed)
            assertFalse(first.isClosed)
        }

    @Test
    fun `a caller that leaves while it disconnects still closes the session`() =
        runTest {
            val store = store()
            val session = store.connect("a")
            session.letsGoAfter = 1.seconds
            runCurrent()
            val caller = launch { store.disconnect("a") }
            runCurrent()

            caller.cancelAndJoin()

            assertTrue(session.isClosed)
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

    @Test
    fun `what the platform says reaches every open session, and one that opens later`() =
        runTest {
            val store = store()
            val early = store.connect("a")

            store.checkConnections()
            store.reachability(false)
            val late = store.connect("b")
            assertEquals(1, early.checks)
            assertEquals(listOf(false), early.networks)
            assertEquals(listOf(false), late.networks)

            store.reachability(true)
            assertEquals(listOf(false, true), late.networks)
        }

    private fun TestScope.store(givesUpAfter: Duration = Duration.ZERO) =
        SessionStore(backgroundScope, GRACE) { _, _ ->
            try {
                delay(DIAL)
            } catch (error: CancellationException) {
                withContext(NonCancellable) { delay(givesUpAfter) }
                throw error
            }
            opened()
        }

    private suspend fun open(): FakeSession {
        delay(DIAL)
        return opened()
    }

    private fun opened(): FakeSession {
        refusal?.let { throw it }
        return FakeSession().also(dialed::add)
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
    var checks = 0
    val networks = mutableListOf<Boolean>()

    /** How long the core takes to give up a question about the health. */
    var letsGoAfter = Duration.ZERO

    val ending = CompletableDeferred<Nothing>()

    override val health =
        merge(reported, flow { emit(ending.await()) })
            .onCompletion { withContext(NonCancellable) { delay(letsGoAfter) } }

    override fun reconnect() {
        reconnects += 1
    }

    override fun checkConnection() {
        checks += 1
    }

    override fun reachability(reachable: Boolean) {
        networks += reachable
    }

    override suspend fun close() {
        isClosed = true
    }
}
