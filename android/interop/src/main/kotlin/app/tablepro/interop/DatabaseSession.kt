package app.tablepro.interop

import app.tablepro.ffi.ColumnSort
import app.tablepro.ffi.ConnectionWarningTag
import app.tablepro.ffi.DataModelTag
import app.tablepro.ffi.DatabaseLayoutTag
import app.tablepro.ffi.KeyListingInfo
import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.ffi.ObjectScopeArg
import app.tablepro.ffi.ObjectSource
import app.tablepro.ffi.RowEstimate
import app.tablepro.ffi.SchemaEntry
import app.tablepro.ffi.ScriptPlanInfo
import app.tablepro.ffi.ServerIdentity
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.ffi.StatementSpan
import app.tablepro.ffi.TableFilterArg
import app.tablepro.ffi.TableName
import app.tablepro.ffi.TableStructure
import kotlinx.coroutines.Dispatchers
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
    dataModel: DataModelTag,
    private val questions: Job? = null,
) : LiveSession {
    internal val handle = Handle(session, TableProException::sessionClosed)

    public val name: String = session.name()
    public val driverId: String = session.driverId()
    public val isReadOnly: Boolean = session.readOnly()

    /** The database this session opened. Null for an engine without databases. */
    public val database: String? = session.database()

    /** Whether another database is another session, a schema of this one, or nothing the engine has. */
    public val databaseLayout: DatabaseLayoutTag = session.databaseLayout()

    /** A key-value store, which has [keys] and neither tables nor views. */
    public val hasKeys: Boolean = dataModel == DataModelTag.KEY_VALUE

    /** The product and the release the connection reached. Null once it is closed. */
    public suspend fun server(): ServerIdentity? = withContext(Dispatchers.Default) { handle.borrow { it.server() } }

    /** What a person should know about how the connection opened. */
    public suspend fun warnings(): List<ConnectionWarningTag> =
        withContext(Dispatchers.Default) { handle.borrow { it.warnings() } }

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

    /** The server's databases. Another one is opened with a session of its own. */
    public suspend fun databases(): List<SchemaEntry> =
        handle.borrow { session -> coreCall { cancel -> session.databases(cancel) } }

    /** The schemas of this database, or the server's databases where they are its schemas. */
    public suspend fun schemas(refresh: Boolean = false): List<SchemaEntry> =
        handle.borrow { session ->
            coreCall { cancel -> if (refresh) session.refreshSchemas(cancel) else session.schemas(cancel) }
        }

    /** What makes an object that is not a table. Null when the server does not say. */
    public suspend fun definition(entry: ObjectEntry): ObjectSource? =
        handle.borrow { session -> coreCall { cancel -> session.objectDefinition(entry, cancel) } }

    /** The columns, indexes and foreign keys of a table or a view. [kind] is the one its [ObjectEntry] has. */
    public suspend fun structure(
        table: TableName,
        kind: ObjectKindTag,
    ): TableStructure = handle.borrow { session -> coreCall { cancel -> session.tableStructure(table, kind, cancel) } }

    /** What the server keeps count of, without reading the table. */
    public suspend fun rowEstimate(table: TableName): RowEstimate =
        handle.borrow { session -> coreCall { cancel -> session.tableRowEstimate(table, cancel) } }

    /** Counts every row on the server, which can take long. */
    public suspend fun rowCount(table: TableName): Long =
        handle.borrow { session -> coreCall { cancel -> session.tableRowCount(table, null, cancel).toLong() } }

    /** The keys that hold [search] anywhere, or match it as a glob such as `user:*`. Blank text finds every key. */
    public suspend fun keys(search: String): KeyListingInfo =
        handle.borrow { session -> coreCall { cancel -> session.keys(search, cancel) } }

    /** Reads one key of a key-value store, a part at a time. */
    public fun openKey(key: String): KeyReader = KeyReader(handle.borrow { it.openKey(key) })

    /**
     * Reads [limit] rows on a connection of the core's pool: those after [after], a page that has ended, or those from
     * [offset].
     */
    public suspend fun readTablePage(
        table: TableName,
        limit: Int,
        offset: Long = 0,
        sort: ColumnSort? = null,
        filter: TableFilterArg? = null,
        after: TablePage? = null,
    ): TablePage {
        val pending = PendingEvents()
        val from = offset.toULong()
        val read =
            handle.borrow { session ->
                coreOpen { cancel ->
                    // The page before must stay open for the call: the core gets the resume as an argument.
                    val resume = after?.resume()
                    try {
                        session.readTablePage(table, sort, filter, limit.toULong(), from, resume, pending, cancel)
                    } finally {
                        resume?.close()
                    }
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

    /** The statements of [sql] as a run sends them, and what Safe Mode wants asked or refuses now. */
    public suspend fun plan(sql: String): ScriptPlanInfo =
        withContext(Dispatchers.Default) { handle.borrow { it.planScript(sql) } }

    /** The statement [caret] is in, or the last one before it. Null where there is none. */
    public suspend fun statementAt(
        sql: String,
        caret: Int,
    ): StatementSpan? = withContext(Dispatchers.Default) { handle.borrow { it.statementAt(sql, caret.toUInt()) } }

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
