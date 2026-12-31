package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import app.tablepro.ffi.EditLock
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.grid.CellContent
import app.tablepro.model.grid.GridCell
import app.tablepro.model.grid.GridCopied
import app.tablepro.model.grid.GridSort
import app.tablepro.model.onMain
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.toSet
import kotlinx.coroutines.flow.transformWhile
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class TableViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    private val changes = TableChanges()
    private val sources = RowSources()
    private val opened = mutableListOf<TableViewModel>()

    @After
    fun end() = onMain { opened.forEach { it.end() } }

    @Test
    fun `a table opens on its first page, the key first, and may be changed`() =
        onMain {
            val state = open("customers").read()

            assertEquals(100, state.rows)
            assertEquals(
                "id",
                state.page
                    ?.grid
                    ?.uiState
                    ?.value
                    ?.columns
                    ?.first()
                    ?.name,
            )
            assertNull(state.page?.lock)
            assertTrue(state.hasNext)
        }

    @Test
    fun `the last page says how many rows there are`() =
        onMain {
            val table = open("customers")
            table.read()

            table.goToPage(3)
            val last = table.read { it.view.number == 3L }

            assertEquals(50, last.rows)
            assertEquals("201", last.firstCell())
            assertEquals(RowCount.Exactly(250), last.rowCount)
            assertFalse(last.hasNext)

            table.previous()
            assertEquals("101", table.read { it.view.number == 2L }.firstCell())
        }

    @Test
    fun `counting asks the server`() =
        onMain {
            val table = open("customers")
            table.read()

            table.count()

            assertEquals(RowCount.Exactly(250), table.uiState.reach { it.rowCount is RowCount.Exactly }.rowCount)
        }

    @Test
    fun `a count stays exact when the estimate comes after it`() =
        onMain {
            val mayAnswer = CompletableDeferred<Unit>()
            shop.estimates.beforeAnswer = mayAnswer::await
            val table = open("customers")
            table.read()
            table.count()
            table.uiState.reach { it.rowCount is RowCount.Exactly }

            mayAnswer.complete(Unit)
            shop.estimates.waitForAnswer()

            assertEquals(RowCount.Exactly(250), table.uiState.value.rowCount)
        }

    @Test
    fun `a sort begins at the first page, and all of the view comes back after the process was killed`() =
        onMain {
            val saved = SavedStateHandle()
            val table = open("customers", saved = saved)
            table.read()
            table.resize(50)
            table.read { it.view.size == 50 }
            table.next()
            table.read { it.view.number == 2L }

            table.sort(GridSort(column = 0, ascending = false))
            assertEquals("250", table.read { it.view.sort != null }.firstCell())
            table.next()
            table.read { it.view.number == 2L }

            val again = open("customers", saved = SavedStateHandle(saved.keys().associateWith { saved[it] })).read()

            assertEquals("200", again.firstCell())
            assertEquals(PageView(50, 50, GridSort(0, ascending = false)), again.view)
        }

    @Test
    fun `an empty table and a view say so`() =
        onMain {
            shop.run("DELETE FROM orders")

            val empty = open("orders").read()
            val view = open("big_orders", ObjectKindTag.VIEW).read()

            assertEquals(0, empty.rows)
            assertEquals(RowCount.Exactly(0), empty.rowCount)
            assertEquals(EditLock.NoPrimaryKey, view.page?.lock)
        }

    @Test
    fun `a table that is gone says why, and shows its rows once it is back`() =
        onMain {
            val table = open("refunds")
            assertNotNull(table.uiState.reach { it.error != null }.error)

            shop.run("CREATE TABLE refunds (id INTEGER PRIMARY KEY)", "INSERT INTO refunds VALUES (7)")
            table.retry()

            assertEquals("7", table.read().firstCell())
        }

    @Test
    fun `picked rows are deleted once the person agrees, and the page is read again`() =
        onMain {
            val table = open("orders")
            val page = checkNotNull(table.read().page)
            page.grid.select { it.toggle(0).toggle(2) }

            table.askToDelete()
            val question = table.uiState.reach { it.delete != null }.delete as SaveStep.Asking
            assertEquals(2, question.deletes)
            assertEquals("nothing goes before the answer", 3, shop.read("SELECT total FROM orders").size)

            table.confirmDelete()

            assertEquals(1, table.uiState.reach { it.rows == 1 }.rows)
            assertEquals(listOf("20"), shop.read("SELECT total FROM orders"))
        }

    @Test
    fun `a delete the server refuses leaves every row, and says why`() =
        onMain {
            shop.run(
                "CREATE TRIGGER keep BEFORE DELETE ON orders WHEN old.customer_id = 2 " +
                    "BEGIN SELECT RAISE(ABORT, 'paid orders stay'); END",
            )
            val table = open("orders")
            checkNotNull(table.read().page).grid.select { it.selectAll(3) }

            table.askToDelete()
            table.uiState.reach { it.delete is SaveStep.Asking }
            table.confirmDelete()

            val step = table.uiState.reach { it.delete is SaveStep.Failed }.delete as SaveStep.Failed
            assertTrue(
                step.error.info.server
                    ?.message
                    .orEmpty(),
                "paid orders stay" in
                    step.error.info.server
                        ?.message
                        .orEmpty(),
            )
            assertEquals(3, shop.read("SELECT total FROM orders").size)
        }

    @Test
    fun `a delete stopped while it connects deletes nothing`() =
        onMain {
            val table = open("orders")
            checkNotNull(table.read().page).grid.select { it.selectAll(2) }
            table.askToDelete()
            table.uiState.reach { it.delete is SaveStep.Asking }
            val isBack = CompletableDeferred<Unit>()
            shop.beforeConnect = isBack::await
            shop.sessions.disconnect(shop.connectionId)

            table.confirmDelete()
            table.uiState.reach { it.delete == SaveStep.Saving }
            table.stopDelete()

            table.uiState.reach { it.delete == null }
            isBack.complete(Unit)
            shop.sessions.connect(shop.connectionId)
            assertEquals(3, shop.read("SELECT total FROM orders").size)
        }

    @Test
    fun `a delete that is stopped says only that`() =
        onMain {
            shop.slowDown("DELETE ON orders")
            val table = open("orders")
            checkNotNull(table.read().page).grid.select { it.selectAll(2) }
            table.askToDelete()
            table.uiState.reach { it.delete is SaveStep.Asking }

            table.confirmDelete()
            shop.waitForWrite()
            table.stopDelete()

            table.uiState.reach { it.delete == SaveStep.Stopped }
            assertEquals(3, shop.read("SELECT total FROM orders").size)
        }

    @Test
    fun `the structure has columns, indexes and foreign keys`() =
        onMain {
            val table = open("orders")

            table.describe()

            val structure = (table.structure.reach { it is StructureState.Loaded } as StructureState.Loaded).structure
            assertEquals(listOf("customer_id", "line", "total"), structure.columns.map { it.name })
            assertTrue(structure.indexes.any { it.name == "orders_by_total" })
            assertEquals("customers", structure.foreignKeys.single().refTable)
        }

    @Test
    fun `the page before stays until the next one is read`() =
        onMain {
            val table = open("customers")
            table.read()
            val pages =
                // It watches from before the next page is asked for: that one can be here at once.
                async(Dispatchers.Unconfined) {
                    table.uiState
                        .map { it.page?.view?.number }
                        .transformWhile { number ->
                            emit(number)
                            number != 2L
                        }.toSet()
                }

            table.next()

            assertEquals(setOf(1L, 2L), pages.await())
        }

    @Test
    fun `a question about rows is still about them after the page was read again`() =
        onMain {
            val table = open("orders")
            val page = checkNotNull(table.read().page)
            page.grid.select { it.toggle(1) }
            table.askToDelete()
            table.uiState.reach { it.delete is SaveStep.Asking }

            shop.run("INSERT INTO orders VALUES (1, 0, 1)")
            table.refresh()
            table.read { it.rows == 4 }
            assertTrue(table.uiState.value.delete is SaveStep.Asking)
            table.confirmDelete()

            table.uiState.reach { it.rows == 3 }
            assertEquals(listOf("1", "9.5", "3.25"), shop.read("SELECT total FROM orders ORDER BY customer_id, line"))
        }

    @Test
    fun `a look for a new row begins with the newest`() =
        onMain {
            val table = open("customers", newestFirst = true)
            assertEquals("250", table.read().firstCell())

            table.sort(null)

            assertEquals("1", table.read { it.view.sort == null }.firstCell())
        }

    @Test
    fun `the rows of a page are let go with the last one who shows them`() =
        onMain {
            val table = open("customers")
            val first = checkNotNull(table.read().page)
            val row = checkNotNull(sources.retain(checkNotNull(first.sourceId)))
            val cell = GridCell(row = 0, column = 1)

            table.next()
            table.read { it.view.number == 2L }
            assertEquals("Customer 1", (first.grid.copyCell(cell) as GridCopied.Text).text)
            row.close()

            assertTrue(runCatching { first.grid.copyCell(cell) }.exceptionOrNull() is IllegalStateException)
            assertNull(sources.retain(first.sourceId.orEmpty()))
        }

    private fun open(
        name: String,
        kind: ObjectKindTag = ObjectKindTag.TABLE,
        saved: SavedStateHandle = SavedStateHandle(),
        newestFirst: Boolean = false,
    ) = TableViewModel(
        TableAddress(shop.connectionId, database = null, schema = null, name),
        kind,
        newestFirst,
        saved,
        shop.sessions,
        sources,
        changes,
        shop.saves(changes),
    ).also(opened::add)

    private suspend fun TableViewModel.read(isIt: (TableUiState) -> Boolean = { true }) =
        uiState.reach { it.page != null && !it.isReading && isIt(it) }

    private val TableUiState.rows get() =
        page
            ?.grid
            ?.uiState
            ?.value
            ?.rowCount

    private suspend fun TableUiState.firstCell(): String? {
        val cells =
            checkNotNull(page)
                .grid.uiState
                .reach { it.isLoaded }
                .cells
        return (cells.row(0).cell(0) as? CellContent.Text)?.text
    }
}
