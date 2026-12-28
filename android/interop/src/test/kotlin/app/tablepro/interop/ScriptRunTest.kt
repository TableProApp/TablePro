package app.tablepro.interop

import app.tablepro.ffi.ScriptEntryInfo
import app.tablepro.ffi.ScriptRunEvent
import app.tablepro.ffi.TransactionStateTag
import app.tablepro.ffi.VerdictTag
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.ClassRule
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration.Companion.seconds

/** A script on the real core and a real SQLite file. */
class ScriptRunTest {
    @get:Rule
    val folder = TemporaryFolder()

    private lateinit var session: DatabaseSession
    private lateinit var editor: QueryEditor

    @Before
    fun open() =
        runBlocking<Unit> {
            session = core.sessions.openFile(File(folder.root, "shop.sqlite").path, create = true)
            editor = session.openEditor()
        }

    @After
    fun close() =
        runBlocking<Unit> {
            editor.close()
            session.close()
        }

    @Test
    fun `each statement says how it ended, and its rows can be read`() =
        runBlocking<Unit> {
            run("CREATE TABLE t (a); INSERT INTO t VALUES (1), (2); SELECT a FROM t").use { run ->
                val events = run.events.toList()

                val batches = events.filterIsInstance<ScriptRunEvent.Batch>()
                assertEquals(listOf(0u, 1u, 2u), batches.map { it.batchIndex })
                assertEquals(ScriptEntryInfo.Command(2uL), batches[1].entries.single())
                val rows = batches[2].entries.single() as ScriptEntryInfo.ResultSet
                assertEquals(2uL, rows.retained)
                val set = checkNotNull(run.resultSet(rows.setIndex.toInt()))
                assertEquals("2", set.window(0L..1L, 0..0, 10).text(1, 0))
                assertTrue(events.last() is ScriptRunEvent.Finished)
            }
        }

    @Test
    fun `a failure stops the script and names its place in the whole text`() =
        runBlocking<Unit> {
            run("SELECT 1;\nSELECT * FROM missing;\nSELECT 2").use { run ->
                val batches = run.events.toList().filterIsInstance<ScriptRunEvent.Batch>()

                assertEquals(listOf(VerdictTag.COMPLETED, VerdictTag.FAILED), batches.map { it.verdict })
                val failed = batches.last().entries.single() as ScriptEntryInfo.Failed
                assertEquals("no such table: missing", failed.info.server?.message)
            }
        }

    @Test
    fun `the end says whether a transaction is left open`() =
        runBlocking<Unit> {
            assertEquals(TransactionStateTag.IN_TRANSACTION, run("BEGIN").use { it.outcome() }.transaction)
            assertEquals(TransactionStateTag.IDLE, run("ROLLBACK").use { it.outcome() }.transaction)
            assertNull(editor.loss())
        }

    @Test
    fun `cancelling the coroutine stops the statement and leaves the editor usable`() =
        runBlocking<Unit> {
            run(ENDLESS).use { run ->
                val waiting = launch(start = CoroutineStart.UNDISPATCHED) { run.outcome() }
                waiting.cancelAndJoin()

                // Left alone it never ends. A stop that comes before the statement was sent leaves nothing to say of it.
                val events = withTimeout(10.seconds) { run.events.toList() }
                val batch = events.filterIsInstance<ScriptRunEvent.Batch>().lastOrNull()
                if (batch != null) assertEquals(ScriptEntryInfo.Cancelled, batch.entries.last())
            }
            run("SELECT 1").use { it.outcome() }
        }

    @Test
    fun `closing a run ends its events and its rows`() =
        runBlocking<Unit> {
            val run = run(ENDLESS)
            val events = async { run.events.toList() }
            run.close()

            withTimeout(10.seconds) { events.await() }
            assertNull(run.resultSet(0))
        }

    @Test
    fun `the statement at the caret is found, and its place counts in characters`() =
        runBlocking<Unit> {
            val sql = "SELECT '日本 😀';\nSELECT 2;\n"

            val second = checkNotNull(session.statementAt(sql, caret = 18))

            assertEquals("SELECT 2", sql.substring(second.start.toInt(), second.end.toInt()))
            assertNull(session.statementAt("  ", caret = 1))
        }

    private suspend fun run(sql: String) = editor.run(session.plan(sql))

    private companion object {
        const val ENDLESS = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n"

        @get:ClassRule
        @JvmStatic
        val storage = TemporaryFolder()
        val core by lazy { hostCore(storage.root) }
    }
}
