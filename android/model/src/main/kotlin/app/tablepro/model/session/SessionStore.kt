package app.tablepro.model.session

import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.LiveSession
import app.tablepro.interop.TableProException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds

public sealed interface SessionState<out S> {
    public data object Closed : SessionState<Nothing>

    public data object Connecting : SessionState<Nothing>

    /** [health] is how the connection is now. The session stays the same while the core reconnects. */
    public data class Open<S>(
        public val session: S,
        public val health: SessionHealthTag,
    ) : SessionState<S>

    public data class Failed(
        public val error: TableProException,
    ) : SessionState<Nothing>
}

/**
 * The process's open connections, one session each. No screen owns one: windows [hold] a connection, and it closes
 * [grace] after the last window lets go. An app that is only hidden still holds its connections.
 *
 * A server whose databases are apart, such as PostgreSQL, needs a session for each one that is open. Those go by the
 * `database` argument, and null is the one the connection was saved with.
 */
public class SessionStore<S : LiveSession>(
    scope: CoroutineScope,
    private val grace: Duration = 5.seconds,
    private val dial: suspend (connectionId: String, database: String?) -> S,
) {
    // A dial that fails must not end the others.
    private val scope = CoroutineScope(scope.coroutineContext + SupervisorJob(scope.coroutineContext.job))
    private val entries = mutableMapOf<Address, Entry<S>>()
    private var hasNetwork = true

    public fun state(
        connectionId: String,
        database: String? = null,
    ): StateFlow<SessionState<S>> = locked { entry(Address(connectionId, database)).state.asStateFlow() }

    /** How often [disconnect] closed the connection. With it, [connect] refuses work from before the last one. */
    public fun disconnects(connectionId: String): Int = locked { entry(Address(connectionId, null)).disconnects }

    /** The app came back, or its network changed. A connection that died meanwhile is dialled again at once. */
    public fun checkConnections(): Unit = forEachOpen { it.checkConnection() }

    /** Whether the device has a network. A session that opens later hears it too. */
    public fun reachability(reachable: Boolean): Unit =
        locked {
            hasNetwork = reachable
            forEachOpen { it.reachability(reachable) }
        }

    /** Tells every open session something. [signal] must not wait: no session can close until it returns. */
    public fun forEachOpen(signal: (S) -> Unit): Unit =
        locked { entries.values.mapNotNull { it.session }.forEach(signal) }

    /** Connects again now. An open transaction is lost. */
    public fun reconnect(
        connectionId: String,
        database: String? = null,
    ): Unit = locked { entries[Address(connectionId, database)]?.session?.reconnect() }

    /** Keeps a connection open for one window until the result is closed. It does not connect. */
    public fun hold(
        connectionId: String,
        database: String? = null,
    ): AutoCloseable =
        locked {
            val entry = entry(Address(connectionId, database))
            entry.holders += 1
            entry.closing?.cancel()
            Hold(entry)
        }

    /**
     * The open session, or a new one. Callers that come while it connects wait for the same dial, and one that is
     * cancelled leaves it to the others. It throws `TableProException` as [SessionState.Failed] carries it, with the
     * code `cancelled` when [disconnect] came first, also when [disconnects] has moved past [since].
     */
    public suspend fun connect(
        connectionId: String,
        database: String? = null,
        since: Int? = null,
    ): S {
        val address = Address(connectionId, database)
        val dial =
            locked {
                if (since != null && since != disconnects(connectionId)) throw TableProException.cancelled()
                val entry = entry(address)
                entry.session?.let { return it }
                entry.dial?.takeIf { it.isActive } ?: startDial(address, entry)
            }
        try {
            return dial.await()
        } catch (_: CancellationException) {
            currentCoroutineContext().ensureActive()
            throw TableProException.cancelled()
        }
    }

    /** Closes the connection for every window, with its other databases, and gives up a dial under way. */
    public suspend fun disconnect(connectionId: String): Unit =
        coroutineScope {
            locked {
                entry(Address(connectionId, null)).disconnects += 1
                entries.filterKeys { it.connectionId == connectionId }.values.toList()
            }.forEach { launch(start = CoroutineStart.UNDISPATCHED) { close(it) } }
        }

    /** Nobody else can reach a session its entry let go of, so a caller that is cancelled still closes it. */
    private suspend fun close(
        entry: Entry<S>,
        onlyUnheld: Boolean = false,
    ): Unit =
        withContext(NonCancellable) {
            val (watcher, session) =
                locked {
                    if (onlyUnheld && entry.holders > 0) return@withContext
                    entry.dial?.cancel()
                    entry.state.value = SessionState.Closed
                    entry.health to entry.release()
                }
            // It asks the session for its health, which a closed one cannot answer.
            watcher?.join()
            session?.closeQuietly()
        }

    private fun startDial(
        address: Address,
        entry: Entry<S>,
    ): Deferred<S> {
        val previous = entry.dial
        entry.state.value = SessionState.Connecting
        // Lazy, so it cannot finish before the entry knows it.
        return scope
            .async(start = CoroutineStart.LAZY) {
                previous?.join()
                val session =
                    try {
                        dial(address.connectionId, address.database)
                    } catch (error: TableProException) {
                        locked { if (isActive) entry.state.value = SessionState.Failed(error) }
                        throw error
                    }
                if (!adopt(entry, session, coroutineContext.job)) {
                    session.closeQuietly()
                    throw CancellationException("disconnected while it connected")
                }
                session
            }.also {
                entry.dial = it
                it.start()
            }
    }

    private fun adopt(
        entry: Entry<S>,
        session: S,
        dial: Job,
    ): Boolean =
        locked {
            if (!dial.isActive) return false
            // The core takes it that there is a network.
            if (!hasNetwork) session.reachability(false)
            entry.session = session
            entry.state.value = SessionState.Open(session, SessionHealthTag.Online)
            entry.health = scope.launch { watch(entry, session) }
            true
        }

    private suspend fun watch(
        entry: Entry<S>,
        session: S,
    ) {
        try {
            session.health.collect { health ->
                locked { if (entry.session === session) entry.state.value = SessionState.Open(session, health) }
            }
        } catch (error: TableProException) {
            val lost =
                locked {
                    if (entry.session !== session) return
                    entry.state.value = SessionState.Failed(error)
                    entry.release()
                }
            lost?.closeQuietly()
        }
    }

    private suspend fun S.closeQuietly() =
        withContext(NonCancellable) {
            try {
                close()
            } catch (_: TableProException) {
                // The core has let go of the connection either way, and there is nothing to do about it.
            }
        }

    private fun entry(address: Address) = entries.getOrPut(address, ::Entry)

    private inline fun <T> locked(work: () -> T): T = synchronized(entries, work)

    private data class Address(
        val connectionId: String,
        val database: String?,
    )

    private class Entry<S> {
        val state = MutableStateFlow<SessionState<S>>(SessionState.Closed)
        var holders = 0
        var disconnects = 0
        var dial: Deferred<S>? = null
        var session: S? = null
        var health: Job? = null
        var closing: Job? = null

        fun release(): S? {
            health?.cancel()
            health = null
            return session.also { session = null }
        }
    }

    private inner class Hold(
        private val entry: Entry<S>,
    ) : AutoCloseable {
        private var isClosed = false

        override fun close(): Unit =
            locked {
                if (isClosed) return
                isClosed = true
                entry.holders -= 1
                if (entry.holders > 0) return
                entry.closing =
                    scope.launch {
                        delay(grace)
                        close(entry, onlyUnheld = true)
                    }
            }
    }
}
