package app.tablepro.interop

import app.tablepro.ffi.ColumnSort
import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectScopeArg
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.ffi.TableFilterArg
import app.tablepro.ffi.TableName
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.withContext
import app.tablepro.ffi.DatabaseSession as CoreDatabaseSession

/**
 * What a connection's owner needs from it, whatever it is connected to. What the platform tells every open session,
 * that the app came back or the network changed, belongs here too.
 */
public interface LiveSession {
    /**
     * How the connection is, starting with now. The core probes and reconnects by itself, and this says what it found.
     * It fails with `ffi.session_closed` once the session is closed.
     */
    public val health: Flow<SessionHealthTag>

    /** Connects again now, the only way out of `SessionHealthTag.Failed`. An open transaction is lost. */
    public fun reconnect()

    /** Asks the server for an answer now, and connects again if there is none. A connection that is fine is left alone. */
    public fun checkConnection()

    /** Says whether the device has a network. Without one, a lost connection waits instead of dialling. */
    public fun reachability(reachable: Boolean)

    public suspend fun close()
}

/**
 * An open connection to a server or a file. Its owner may close it for every window at any moment, so each call on a
 * closed one throws the core's `ffi.session_closed`.
 */
public class DatabaseSession internal constructor(
    session: CoreDatabaseSession,
    private val questions: Job? = null,
) : LiveSession {
    private val handle = Handle(session, TableProException::sessionClosed)

    public val name: String = session.name()
    public val driverId: String = session.driverId()
    public val isReadOnly: Boolean = session.readOnly()

    override val health: Flow<SessionHealthTag> =
        flow {
            var seen = handle.borrow { it.health() }
            while (true) {
                emit(seen)
                seen = handle.borrow { session -> coreCall { cancel -> session.healthChange(seen, cancel) } }
            }
        }

    override fun reconnect(): Unit = handle.borrow { it.reconnect() }

    override fun checkConnection(): Unit = handle.borrow { it.checkConnection() }

    override fun reachability(reachable: Boolean): Unit = handle.borrow { it.reachability(reachable) }

    /** Tables, views and the rest of what [scope] holds, from the core's catalog unless [refresh] reads it again. */
    public suspend fun objects(
        scope: ObjectScopeArg = ObjectScopeArg.DefaultSchema,
        refresh: Boolean = false,
    ): List<ObjectEntry> =
        handle.borrow { session ->
            coreCall { cancel ->
                if (refresh) session.refreshObjects(scope, cancel) else session.objects(scope, cancel)
            }
        }

    /** Reads [limit] rows from [offset] on a connection of the core's pool. */
    public suspend fun readTablePage(
        table: TableName,
        limit: Int,
        offset: Long = 0,
        sort: ColumnSort? = null,
        filter: TableFilterArg? = null,
    ): TablePage {
        val pending = PendingEvents()
        val read =
            handle.borrow { session ->
                coreOpen { cancel ->
                    session.readTablePage(table, sort, filter, limit.toULong(), offset.toULong(), null, pending, cancel)
                }
            }
        return TablePage(read, pending)
    }

    /** [refresh] reads the table's columns again instead of taking the ones the core knows. */
    public suspend fun openTableEditor(
        table: TableName,
        refresh: Boolean = false,
    ): TableEditor =
        TableEditor(
            handle.borrow { session -> coreOpen { cancel -> session.tableEditor(table, refresh, cancel) } },
        )

    /** [database] opens it in another of the server's databases. */
    public suspend fun openEditor(database: String? = null): QueryEditor =
        QueryEditor(
            handle.borrow { session ->
                coreOpen({ QueryEditor(it).close() }) { cancel -> session.openEditor(database, cancel) }
            },
        )

    /**
     * Writes the whole database file to [path], with what its write-ahead log still holds. An encrypted one keeps its
     * key.
     */
    public suspend fun backUpFile(path: String): Unit =
        handle.borrow { session -> coreCall { cancel -> session.backUpFile(path, cancel) } }

    /** Disconnects. The query editors opened from it close on their own. */
    override suspend fun close(): Unit =
        withContext(NonCancellable) {
            if (handle.isClosed) return@withContext
            questions?.cancel()
            handle.borrow { session ->
                handle.close()
                coreCall { _ -> session.disconnect() }
            }
        }
}
