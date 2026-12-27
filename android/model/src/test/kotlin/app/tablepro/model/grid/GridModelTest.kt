package app.tablepro.model.grid

import app.tablepro.ffi.GridCopyFormat
import app.tablepro.ffi.RunEvent
import app.tablepro.ffi.ValueKind
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.QueryEditor
import app.tablepro.interop.QueryRun
import app.tablepro.interop.ResultSet
import app.tablepro.interop.hostCore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration.Companion.seconds

/** The model on the real core and a real SQLite result. */
class GridModelTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private lateinit var session: DatabaseSession
    private lateinit var editor: QueryEditor
    private val runs = mutableListOf<QueryRun>()

    @Before
    fun open() =
        runBlocking {
            session =
                hostCore(folder.newFolder()).sessions.openFile(File(folder.root, "grid.sqlite").path, create = true)
            editor = session.openEditor()
        }

    @After
    fun close() =
        runBlocking {
            scope.cancel()
            runs.forEach(QueryRun::close)
            editor.close()
            session.close()
        }

    @Test
    fun `the first rows come with the columns, the key column first`() =
        runBlocking<Unit> {
            val grid =
                GridModel(
                    query("$NUMBERS SELECT 'row ' || i AS name, i AS id, NULL AS note FROM n"),
                    3,
                    scope,
                    keyColumn = 1,
                )

            val state = grid.reach { it.isLoaded }

            assertEquals(listOf("id", "name", "note"), state.columns.map(GridColumn::name))
            assertEquals(listOf(1, 0, 2), state.columns.map(GridColumn::index))
            assertEquals(1000, state.rowCount)
            assertTrue(state.isFinished)
            assertEquals(CellContent.Text("row 5", isCut = false, ValueKind.TEXT), state.cells.row(4).cell(0))
            assertEquals(CellContent.Text("5", isCut = false, ValueKind.INTEGER), state.cells.row(4).cell(1))
            assertSame(CellContent.Null, state.cells.row(4).cell(2))
        }

    @Test
    fun `a column's sample is the longest of the first rows`() =
        runBlocking<Unit> {
            val grid =
                GridModel(
                    query("$NUMBERS SELECT CASE i WHEN 7 THEN 'the longest one' ELSE 'zz' END, NULL FROM n"),
                    2,
                    scope,
                )

            assertEquals(listOf("the longest one", ""), grid.reach { it.isLoaded }.columns.map(GridColumn::sample))
        }

    @Test
    fun `cells are read when they come on the screen, with the ones around them`() =
        runBlocking<Unit> {
            val grid = GridModel(query("$NUMBERS SELECT $WIDE FROM n"), 40, scope, keyColumn = 39)
            grid.reach { it.isLoaded }
            assertNull(
                grid.uiState.value.cells
                    .row(500)
                    .cell(0),
            )

            grid.show(rows = 500..520, columns = 0..5)

            val cells = grid.reach { it.cells.row(560).cell(20) != null && it.cells.row(500).cell(0) != null }.cells
            assertEquals("501", (cells.row(500).cell(0) as CellContent.Text).text)
            assertEquals("the key column shows too", "540", (cells.row(500).cell(39) as CellContent.Text).text)
            assertEquals("and the rows before", "471", (cells.row(470).cell(0) as CellContent.Text).text)
            assertNull(cells.row(900).cell(0))
        }

    @Test
    fun `a row stays equal while others are read, so it is not drawn again`() =
        runBlocking<Unit> {
            val grid = GridModel(query("$NUMBERS SELECT i FROM n"), 1, scope)
            val before = grid.reach { it.isLoaded }.cells.row(3)

            grid.show(rows = 500..520, columns = 0..0)

            assertEquals(before, grid.reach { it.cells.row(500).cell(0) != null }.cells.row(3))
        }

    @Test
    fun `rows that arrive later show after a refresh`() =
        runBlocking<Unit> {
            val run =
                editor
                    .run(
                        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400000) SELECT i FROM n",
                    )
            runs += run
            lateinit var grid: GridModel
            run.events.collect { event ->
                if (event is RunEvent.ResultSetStarted) grid = GridModel(checkNotNull(run.resultSet(0)), 1, scope)
                if (event is RunEvent.RowsAppended || event is RunEvent.ResultSetFinished) grid.refresh()
            }

            val state = grid.reach { it.isFinished }

            assertEquals(checkNotNull(run.resultSet(0)).rowCount().toInt(), state.rowCount)
            grid.show(rows = state.rowCount - 5 until state.rowCount, columns = 0..0)
            grid.reach { it.cells.row(state.rowCount - 1).cell(0) != null }
        }

    @Test
    fun `a result without rows is loaded and empty`() =
        runBlocking<Unit> {
            val state = GridModel(query("SELECT 1 AS id WHERE 0"), 1, scope).reach { it.isLoaded }

            assertEquals(0, state.rowCount)
            assertEquals(listOf("id"), state.columns.map(GridColumn::name))
        }

    @Test
    fun `a long value is cut for the screen and whole in a copy`() =
        runBlocking<Unit> {
            val grid = GridModel(query("SELECT 1, printf('%.300c', 'x')"), 2, scope)
            val cell =
                grid
                    .reach { it.isLoaded }
                    .cells
                    .row(0)
                    .cell(1) as CellContent.Text
            assertTrue(cell.isCut)
            assertNull("nothing is picked yet", grid.copy())

            grid.select { it.moveTo(GridCell(0, 1)) }

            assertEquals(GridCopied.Text("x".repeat(300), rows = null), grid.copy())
        }

    @Test
    fun `picked rows are copied in the order shown, without the columns that only address them`() =
        runBlocking<Unit> {
            val grid =
                GridModel(
                    query("$NUMBERS SELECT 'row ' || i AS name, i AS id, i * 2 AS hidden FROM n"),
                    2,
                    scope,
                    keyColumn = 1,
                )
            grid.reach { it.isLoaded }

            grid.select { it.toggle(6).toggle(2) }

            assertEquals(
                GridCopied.Text("id,name\n3,row 3\n7,row 7", rows = 2),
                (grid.copy(GridCopyFormat.CSV_WITH_HEADERS) as GridCopied.Text).unix(),
            )
        }

    @Test
    fun `a copy Android would refuse says so`() =
        runBlocking<Unit> {
            val grid = GridModel(query("SELECT printf('%.300000c', 'x')"), 1, scope)
            grid.reach { it.isLoaded }

            assertSame(GridCopied.TooLarge, grid.copyCell(GridCell(0, 0)))
        }

    private fun GridCopied.Text.unix() = copy(text = text.replace("\r\n", "\n").trimEnd())

    private suspend fun GridModel.reach(state: (GridUiState) -> Boolean) =
        withTimeout(10.seconds) { uiState.first(state) }

    private suspend fun query(sql: String): ResultSet {
        val run = editor.run(sql)
        runs += run
        run.outcome()
        return checkNotNull(run.resultSet(0)) { sql }
    }

    private companion object {
        const val NUMBERS = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)"
        val WIDE = (0 until 40).joinToString { "i + $it" }
    }
}
