package app.tablepro.model.query

import app.tablepro.ffi.SafeModeTag
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Prompter
import app.tablepro.interop.TableProCore
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.rules.TemporaryFolder
import java.io.File
import java.util.UUID
import kotlin.time.Duration.Companion.seconds

/** A process with a saved connection to a SQLite file that has a table of three orders. */
public class Shop : TemporaryFolder() {
    public lateinit var core: TableProCore
        private set
    public lateinit var sessions: SessionStore<DatabaseSession>
        private set
    public lateinit var queries: QueryStore
        private set
    public lateinit var id: String
        private set
    public val loaded: Deferred<TableProCore> get() = CompletableDeferred(core)
    private lateinit var process: CoroutineScope
    private lateinit var file: File

    override fun before() {
        super.before()
        file = File(root, "shop.sqlite")
        core = hostCore(newFolder("core"))
        start()
        runBlocking {
            core.sessions.openFile(file.path, create = true).close()
            id = core.library.save(sqliteConnection("Shop", file)).id
            val setup = query("setup")
            setup
                .run(
                    "CREATE TABLE orders (id INTEGER PRIMARY KEY, total); " +
                        "INSERT INTO orders VALUES (1, 40), (2, 75), (3, 9)",
                )
            queries.delete(setup.key)
            core.history.clear(id)
        }
    }

    override fun after() {
        process.cancel()
        super.after()
    }

    /** The process ends without a word to anybody, and starts again. */
    public fun restart() {
        process.cancel()
        start()
    }

    public suspend fun safeMode(mode: SafeModeTag) {
        core.library.save(sqliteConnection("Shop", file).copy(id = id, safeMode = mode))
        sessions.disconnect(id)
    }

    /** The query a test calls [name]. The core only takes a UUID. */
    public fun key(name: String): QueryKey = QueryKey(id, UUID.nameUUIDFromBytes(name.toByteArray()).toString())

    public fun query(name: String = "a"): OpenQuery = queries.query(key(name))

    public suspend fun OpenQuery.start(sql: String): Job =
        checkNotNull(run(sessions.connect(id).plan(sql), sql, offset = 0))

    /** Runs all of [sql] and waits for the end. */
    public suspend fun OpenQuery.run(sql: String): QueryState {
        start(sql).join()
        return state.value
    }

    private fun start() {
        process = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val noQuestions = Prompter { error("nothing should be asked") }
        sessions = SessionStore(process) { id, database -> core.sessions.connect(id, noQuestions, database) }
        queries = QueryStore(process, loaded, sessions)
    }
}

/** It runs until it is stopped. */
public const val ENDLESS: String =
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n"

/** The first value that is [wanted]. */
public suspend fun <T> Flow<T>.reach(wanted: suspend (T) -> Boolean): T = withTimeout(10.seconds) { first(wanted) }
