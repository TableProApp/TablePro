package app.tablepro.model.browse

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewmodel.CreationExtras
import app.tablepro.ffi.RunOutcome
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Prompter
import app.tablepro.interop.RowEstimates
import app.tablepro.interop.TableProCore
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.background.RunningWrites
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertTrue
import org.junit.rules.ExternalResource
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.reflect.KClass
import kotlin.time.Duration.Companion.seconds

/** A saved connection to a SQLite shop, on the real core. */
public class Shop : ExternalResource() {
    private val folder = TemporaryFolder()
    private val process = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private lateinit var core: TableProCore
    public lateinit var file: File
        private set
    public lateinit var sessions: SessionStore<DatabaseSession>
        private set
    public lateinit var connectionId: String
        private set

    /** What a connection waits for or fails with before it is made. */
    public var beforeConnect: suspend () -> Unit = {}

    public val estimates: RowEstimates = RowEstimates()

    override fun before() {
        folder.create()
        core = hostCore(folder.newFolder())
        file = File(folder.root, "shop.sqlite")
        sessions =
            SessionStore(process) { id, database ->
                beforeConnect()
                estimates.of(core.sessions.connect(id, Prompter { error("nothing should be asked") }, database))
            }
        runBlocking {
            core.sessions.openFile(file.path, create = true).close()
            connectionId = core.library.save(sqliteConnection("Shop", file)).id
            run(*SCHEMA)
        }
    }

    override fun after() {
        runBlocking { sessions.disconnect(connectionId) }
        process.cancel()
        folder.delete()
    }

    /** What the process has for saving rows, which tells [changes]. */
    public fun saves(changes: TableChanges): RowSaves = RowSaves(process, RunningWrites(), changes)

    /** Makes [change], such as "UPDATE ON orders", go on until it is stopped. */
    public suspend fun slowDown(change: String): Unit =
        run(
            "CREATE VIEW endless AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n",
            "CREATE TRIGGER slow AFTER $change BEGIN SELECT count(*) FROM endless; END",
        )

    /** Until a statement has written something it can still take back. SQLite keeps a journal from then on. */
    public suspend fun waitForWrite(): Unit =
        withTimeout(10.seconds) { while (!File("${file.path}-journal").exists()) delay(10) }

    /** Runs statements as another program would, past the session under test. */
    public suspend fun run(vararg statements: String) {
        val session = core.sessions.openFile(file.path)
        val editor = session.openEditor()
        for (statement in statements) {
            editor.run(statement).use { run ->
                val outcome = run.outcome()
                assertTrue("$statement: $outcome", outcome is RunOutcome.Completed)
            }
        }
        editor.close()
        session.close()
    }

    /** The first column of what [query] returns. */
    public suspend fun read(query: String): List<String?> {
        val session = core.sessions.openFile(file.path)
        val editor = session.openEditor()
        val values =
            editor.run(query).use { run ->
                run.outcome()
                val rows = checkNotNull(run.resultSet(0))
                List(rows.rowCount().toInt()) { rows.cellText(it.toLong(), 0) }
            }
        editor.close()
        session.close()
        return values
    }

    private companion object {
        val SCHEMA =
            arrayOf(
                "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT, " +
                    "is_active BOOLEAN NOT NULL DEFAULT 1, shout TEXT GENERATED ALWAYS AS (upper(name)) VIRTUAL)",
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 250) " +
                    "INSERT INTO customers (id, name, email) " +
                    "SELECT i, 'Customer ' || i, CASE WHEN i % 3 = 0 THEN NULL ELSE 'c' || i || '@example.com' END FROM n",
                "CREATE TABLE orders (customer_id INTEGER NOT NULL REFERENCES customers (id), line INTEGER NOT NULL, " +
                    "total DECIMAL(10, 2), PRIMARY KEY (customer_id, line))",
                "INSERT INTO orders VALUES (1, 1, 9.5), (1, 2, 20), (2, 1, 3.25)",
                "CREATE INDEX orders_by_total ON orders (total)",
                "CREATE TABLE notes (body TEXT)",
                "INSERT INTO notes VALUES ('no key here')",
                "CREATE VIEW big_orders AS SELECT * FROM orders WHERE total > 5",
                "CREATE TRIGGER keep_notes BEFORE DELETE ON notes BEGIN SELECT RAISE(ABORT, 'notes are kept'); END",
            )
    }
}

public suspend fun <T> StateFlow<T>.reach(state: (T) -> Boolean): T =
    try {
        withTimeout(10.seconds) { first(state) }
    } catch (error: TimeoutCancellationException) {
        throw AssertionError("still $value", error)
    }

/** What the owner of a view model does at its end. */
public fun ViewModel.end() {
    val store = ViewModelStore()
    val factory =
        object : ViewModelProvider.Factory {
            @Suppress("UNCHECKED_CAST")
            override fun <T : ViewModel> create(
                modelClass: KClass<T>,
                extras: CreationExtras,
            ): T = this@end as T
        }
    ViewModelProvider.create(store, factory)[this::class]
    store.clear()
}
