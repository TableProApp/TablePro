package app.tablepro.interop

import app.cash.turbine.test
import app.tablepro.ffi.CellEdit
import app.tablepro.ffi.EditStart
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.ffi.RowSaveOutcome
import app.tablepro.ffi.RunEvent
import app.tablepro.ffi.RunOutcome
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.ffi.TableName
import app.tablepro.ffi.ValueKind
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.ClassRule
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration.Companion.seconds

/** The wrappers on the real core and a real SQLite file. */
class SqliteTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val people = TableName(schema = null, name = "people")
    private lateinit var file: File
    private lateinit var session: DatabaseSession
    private lateinit var editor: QueryEditor

    @Before
    fun open() =
        runBlocking<Unit> {
            file = File(folder.root, "people.sqlite")
            session = core.sessions.openFile(file.path, create = true)
            editor = session.openEditor()
            finish("CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT)")
            finish(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000) " +
                    "INSERT INTO people SELECT i, 'Nguyễn ' || i, CASE WHEN i % 3 = 0 THEN NULL ELSE '日本 ' || i END FROM n",
            )
        }

    @After
    fun close() =
        runBlocking<Unit> {
            editor.close()
            session.close()
        }

    @Test
    fun `lists the tables of a file`() =
        runBlocking<Unit> {
            val objects = session.objects(refresh = true)

            assertEquals(listOf("people" to ObjectKindTag.TABLE), objects.map { it.name to it.kind })
        }

    @Test
    fun `reads a page of a table through a window`() =
        runBlocking<Unit> {
            session.readTablePage(people, limit = 100, offset = 200).use { page ->
                assertTrue(page.run.outcome() is RunOutcome.Completed)
                val rows = checkNotNull(page.run.resultSet(0))
                assertEquals(3, page.visibleColumns)
                assertEquals(listOf("id", "name", "note"), rows.columns().take(3).map { it.name })

                val window = rows.window(rows = 10L..19L, columns = 0..2, maxChars = 100)

                assertEquals(100L, window.totalRows)
                assertEquals(10L..19L, window.rows)
                assertTrue(window.isFinished)
                assertEquals("211", window.text(10, 0))
                assertEquals(211L, window.raw(10, 0))
                assertEquals(ValueKind.INTEGER, window.kind(10, 0))
                assertEquals("Nguyễn 211", window.text(10, 1))
                assertEquals("日本 211", window.text(10, 2))
                assertNull(window.text(12, 2))
                assertThrows(IndexOutOfBoundsException::class.java) { window.text(20, 0) }
            }
        }

    @Test
    fun `a window is cut to the rows there are, and its texts to the length asked for`() =
        runBlocking<Unit> {
            finish("SELECT name FROM people ORDER BY id LIMIT 5") { run ->
                val window = checkNotNull(run.resultSet(0)).window(rows = 3L..50L, columns = 0..9, maxChars = 6)

                assertEquals(3L..4L, window.rows)
                assertEquals(0..0, window.columns)
                assertEquals("Nguyễn", window.text(3, 0))
                assertTrue(window.isTruncated(3, 0))
            }
        }

    @Test
    fun `a window outlives the next one and the result set`() =
        runBlocking<Unit> {
            finish("SELECT id FROM people ORDER BY id") { run ->
                val rows = checkNotNull(run.resultSet(0))
                val first = rows.window(rows = 0L..9L, columns = 0..0, maxChars = 10)
                rows.window(rows = 500L..509L, columns = 0..0, maxChars = 10)
                rows.close()

                assertEquals("1", first.text(0, 0))
            }
        }

    @Test
    fun `a closed result set refuses every read`() {
        lateinit var rows: ResultSet
        runBlocking { finish("SELECT 1") { run -> rows = checkNotNull(run.resultSet(0)) } }

        assertThrows(IllegalStateException::class.java) { rows.rowCount() }
        assertThrows(IllegalStateException::class.java) { runBlocking { rows.window(0L..0L, 0..0, 10) } }
    }

    @Test
    fun `edits a row and saves it`() =
        runBlocking<Unit> {
            session.readTablePage(people, limit = 10).use { page ->
                page.run.outcome()
                val rows = checkNotNull(page.run.resultSet(0))
                session.openTableEditor(people).use { edits ->
                    assertNull(edits.lock(rows))
                    assertEquals(
                        EditStart.Editable("Nguyễn 2", isNull = false),
                        edits.editStart(rows, row = 1, column = 1),
                    )
                    assertTrue(edits.setCell(rows, row = 1, column = 1, CellEdit.Text("Trần")).hasChanges)
                    assertEquals(1, edits.preview().statements.size)

                    assertEquals(RowSaveOutcome.Saved(1uL), edits.save(rows, confirmed = false))
                }
            }

            assertEquals("Trần", value("SELECT name FROM people WHERE id = 2"))
        }

    @Test
    fun `a statement the server refuses ends the run with its code`() =
        runBlocking<Unit> {
            editor.run("SELECT * FROM missing").use { run ->
                val outcome = run.outcome()

                assertTrue("$outcome", outcome is RunOutcome.Failed)
                outcome as RunOutcome.Failed
                assertEquals("driver.server", outcome.info.code)
                assertEquals("no such table: missing", outcome.info.server?.message)
            }
        }

    @Test
    fun `cancelling the coroutine stops the statement and says so`() =
        runBlocking<Unit> {
            editor.run(ENDLESS).use { run ->
                var outcome: RunOutcome? = null
                val waiting = launch(start = CoroutineStart.UNDISPATCHED) { outcome = run.outcome() }
                waiting.cancelAndJoin()

                assertSame(RunOutcome.Cancelled, outcome)
            }
            assertEquals("1", value("SELECT 1"))
        }

    @Test
    fun `the events of a run end with how it finished`() =
        runBlocking<Unit> {
            editor.run("SELECT * FROM people").use { run ->
                val events = run.events.toList()

                assertTrue(events.first() is RunEvent.ResultSetStarted)
                assertEquals(1000uL, events.filterIsInstance<RunEvent.RowsAppended>().last().rowCount)
                assertTrue((events.last() as RunEvent.Finished).outcome is RunOutcome.Completed)
            }
        }

    @Test
    fun `closing a run ends its events`() =
        runBlocking<Unit> {
            val run = editor.run(ENDLESS)
            val events = async(Dispatchers.Default) { run.events.toList() }
            run.close()

            withTimeout(10.seconds) { events.await() }
        }

    @Test
    fun `a caller that leaves after the run was closed ends as cancelled`() =
        runBlocking<Unit> {
            val run = editor.run(ENDLESS)
            val waiting = launch(start = CoroutineStart.UNDISPATCHED) { run.outcome() }
            run.close()
            run.cancel()

            waiting.cancelAndJoin()

            assertNull("a collector that is behind may still ask", run.resultSet(0))
        }

    @Test
    fun `a file that is not a database is refused with a code`() {
        val notes =
            File(folder.root, "notes.txt").apply { writeText("not a database, though it is long enough to be read") }

        val error = assertThrows(TableProException::class.java) { runBlocking { core.sessions.openFile(notes.path) } }

        assertEquals(error.info.toString(), "ffi.no_file_engine", error.code)
    }

    @Test
    fun `health starts with now and fails once the session is closed`() =
        runBlocking<Unit> {
            val other = core.sessions.openFile(file.path)
            other.health.test {
                assertSame(SessionHealthTag.Online, awaitItem())
                other.close()
                assertEquals("ffi.session_closed", (awaitError() as TableProException).code)
            }
        }

    @Test
    fun `a session someone else closed answers with the core's code`() =
        runBlocking<Unit> {
            val other = core.sessions.openFile(file.path)
            other.close()
            other.close()

            val calls =
                listOf<suspend () -> Unit>(
                    { other.objects() },
                    { other.readTablePage(people, limit = 1) },
                    { other.openTableEditor(people) },
                    { other.openEditor() },
                    { other.health.collect {} },
                    { other.reconnect() },
                )
            val codes =
                calls.map { call -> assertThrows(TableProException::class.java) { runBlocking { call() } }.code }

            assertEquals(setOf("ffi.session_closed"), codes.toSet())
        }

    @Test
    fun `waiting for a loss ends as cancelled when the editor closes`() =
        runBlocking<Unit> {
            val other = session.openEditor()
            val waiting =
                async(start = CoroutineStart.UNDISPATCHED) {
                    try {
                        other.waitForLoss()
                        null
                    } catch (error: TableProException) {
                        error.code
                    }
                }

            other.close()

            assertEquals("cancelled", withTimeout(10.seconds) { waiting.await() })
        }

    private suspend fun finish(
        sql: String,
        read: suspend (QueryRun) -> Unit = {},
    ) = editor.run(sql).use { run ->
        val outcome = run.outcome()
        check(outcome is RunOutcome.Completed) { "$sql: $outcome" }
        read(run)
    }

    private suspend fun value(sql: String): String? {
        var value: String? = null
        finish(sql) { run -> value = checkNotNull(run.resultSet(0)).cellText(0, 0) }
        return value
    }

    private companion object {
        const val ENDLESS = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n"

        @get:ClassRule
        @JvmStatic
        val storage = TemporaryFolder()
        val core by lazy { hostCore(storage.root) }
    }
}
