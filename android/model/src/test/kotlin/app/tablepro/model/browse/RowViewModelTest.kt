package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import app.tablepro.ffi.EditLock
import app.tablepro.interop.TableProException
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.grid.GridCopied
import app.tablepro.model.grid.GridSort
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class RowViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    private val changes = TableChanges()
    private val opened = mutableListOf<RowViewModel>()

    @After
    fun end() = opened.forEach { it.end() }

    @Test
    fun `a row shows every column with its type, and moves to the next one`() =
        runBlocking<Unit> {
            val row = open("customers", place = 1)
            val state = row.view()

            assertEquals(listOf("id", "name", "email", "is_active", "shout"), state.fields.map { it.name })
            assertTrue(state.fields.first().isKey)
            assertEquals("Customer 2", state.text("name"))
            assertEquals("CUSTOMER 2", state.text("shout"))
            assertEquals(2L, state.number)

            row.next()

            val next = row.view { it.number == 3L }
            assertSame(FieldValue.Null, next.fields.single { it.name == "email" }.value)
        }

    @Test
    fun `a long value is cut until more is asked for, and copied whole`() =
        runBlocking<Unit> {
            shop.run("UPDATE customers SET name = '${"long ".repeat(10_000)}' WHERE id = 1")
            val row = open("customers", place = 0)
            val name = row.view().fields[1]
            assertTrue((name.value as FieldValue.Text).isCut)

            row.showMore(name.column)

            val more = row.view { !it.fields[1].isCut }.fields[1].value as FieldValue.Text
            assertTrue(more.isLongest)
            assertEquals(50_000, (row.copy(name.column) as GridCopied.Text).text.length)
        }

    @Test
    fun `a change is saved, and the row is shown as the database has it`() =
        runBlocking<Unit> {
            val row = open("customers", place = 1)
            row.startEditing()

            row.type("name", "Ada")
            row.change(row.column("email"), FieldDraft.Null)
            row.save()

            val state = row.view()
            assertEquals("Ada", state.text("name"))
            assertEquals("the server made this one", "ADA", state.text("shout"))
            assertEquals(listOf("Ada"), shop.read("SELECT name FROM customers WHERE id = 2 AND email IS NULL"))
        }

    @Test
    fun `a table hears about a change`() =
        runBlocking<Unit> {
            val heard = async { changes.of(address("customers")).first() }
            yield()
            val row = open("customers", place = 1)
            row.startEditing()

            row.type("name", "Ada")
            row.save()

            assertEquals("customers", heard.await().name)
        }

    @Test
    fun `the key and a generated column say why they cannot be typed in`() =
        runBlocking<Unit> {
            val locks = open("customers", place = 0).startEditing().fields.associate { it.name to it.lock }

            assertEquals(
                mapOf(
                    "id" to FieldLock.Key,
                    "name" to null,
                    "email" to null,
                    "is_active" to null,
                    "shout" to FieldLock.Filled,
                ),
                locks,
            )
        }

    @Test
    fun `text the column cannot hold is refused at the field, and nothing is sent`() =
        runBlocking<Unit> {
            shop.run("CREATE TABLE stock (id INTEGER PRIMARY KEY, amount INTEGER)", "INSERT INTO stock VALUES (1, 5)")
            val row = open("stock", place = 0)
            row.startEditing()

            row.type("amount", "many")
            assertNull("not while it is typed", row.editing { it.hasChanges }.field("amount").problem)
            row.save()

            assertEquals(
                "edit.invalid_integer",
                row.editing { it.field("amount").problem != null }.field("amount").problem,
            )
            assertEquals(listOf("5"), shop.read("SELECT amount FROM stock"))
        }

    @Test
    fun `a save the server refuses keeps what was typed`() =
        runBlocking<Unit> {
            shop.run("CREATE UNIQUE INDEX one_email ON customers (email)")
            val row = open("customers", place = 1)
            row.startEditing()

            row.type("email", "c1@example.com")
            row.save()

            val state = row.editing { it.step is SaveStep.Failed }
            assertEquals(FieldDraft.Text("c1@example.com"), state.field("email").draft)
            assertEquals(listOf("c2@example.com"), shop.read("SELECT email FROM customers WHERE id = 2"))

            row.dismissStep()
            row.type("email", "ada@example.com")
            row.save()
            assertEquals("ada@example.com", row.view().text("email"))
        }

    @Test
    fun `what was typed comes back after the process was killed, on the same row though it moved`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            val view = PageView(sort = GridSort(column = 1, ascending = true))
            val row = open("customers", place = 3, view, saved)
            val number = row.view().text("id")
            row.startEditing()
            row.type("name", "Ada")
            shop.run("INSERT INTO customers (id, name) VALUES (900, 'A before all')")

            val again = open("customers", place = 3, view, SavedStateHandle(saved.keys().associateWith { saved[it] }))

            val state = again.editing { true }
            assertEquals(FieldDraft.Text(checkNotNull(number)), state.field("id").start)
            assertEquals(FieldDraft.Text("Ada"), state.field("name").draft)
            assertEquals(5L, state.number)
        }

    @Test
    fun `a change taken back is no change`() =
        runBlocking<Unit> {
            val row = open("customers", place = 0)
            row.startEditing()

            row.type("name", "Ada")
            assertTrue(row.editing { it.hasChanges }.hasChanges)
            row.type("name", "Customer 1")

            assertFalse(row.editing { !it.hasChanges }.hasChanges)
            row.save()
            row.view()
        }

    @Test
    fun `a boolean is true or false, however the engine writes it`() =
        runBlocking<Unit> {
            val row = open("customers", place = 1)
            assertEquals(FieldDraft.Toggle(true), row.startEditing().field("is_active").start)

            row.change(row.column("is_active"), FieldDraft.Toggle(false))
            row.save()

            row.view()
            assertEquals(listOf("0"), shop.read("SELECT is_active FROM customers WHERE id = 2"))
        }

    @Test
    fun `a new row asks for what the server does not fill in`() =
        runBlocking<Unit> {
            val row = open("customers", place = null)
            val start = row.editing { true }
            assertEquals(FieldDraft.Default, start.field("is_active").start)

            row.save()
            assertEquals("edit.required", row.editing { it.field("name").problem != null }.field("name").problem)

            row.type("name", "Ada")
            row.change(row.column("is_active"), FieldDraft.Toggle(false))
            row.save()

            row.uiState.reach { it == RowUiState.Done }
            assertEquals(listOf("0"), shop.read("SELECT is_active FROM customers WHERE name = 'Ada'"))
        }

    @Test
    fun `a row is deleted once the person agrees`() =
        runBlocking<Unit> {
            val row = open("orders", place = 1)
            row.view()

            row.askToDelete()
            assertEquals(1, (row.view { it.delete != null }.delete as SaveStep.Asking).deletes)
            row.confirmDelete()

            row.uiState.reach { it == RowUiState.Done }
            assertEquals(listOf("9.5", "3.25"), shop.read("SELECT total FROM orders ORDER BY customer_id"))
        }

    @Test
    fun `a row without a key can only be read`() =
        runBlocking<Unit> {
            val row = open("notes", place = 0)
            assertEquals(EditLock.NoPrimaryKey, row.view().lock)

            row.edit()

            assertEquals("no key here", row.view().text("body"))
        }

    @Test
    fun `a row that is no longer there says so`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            open("orders", place = 2, saved = saved).view()
            shop.run("DELETE FROM orders WHERE customer_id = 2")

            val again = open("orders", place = 2, saved = SavedStateHandle(saved.keys().associateWith { saved[it] }))

            again.uiState.reach { it == RowUiState.Gone() }
        }

    @Test
    fun `a row other rows pushed off its page is still the one that is edited`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            val view = PageView(size = 50, sort = GridSort(column = 1, ascending = true))
            val row = open("customers", place = 49, view, saved)
            val name = checkNotNull(row.view().text("name"))
            row.startEditing()
            row.type("email", "ada@example.com")
            shop.run("INSERT INTO customers (id, name) VALUES (900, 'A before all')")

            val again = open("customers", place = 49, view, saved.copy())

            val state = again.editing { true }
            assertEquals(FieldDraft.Text(name), state.field("name").start)
            assertNull("its place in the table is not known", state.number)
            again.save()
            assertFalse(again.view().run { hasPrevious || hasNext })
            assertEquals(listOf(name), shop.read("SELECT name FROM customers WHERE email = 'ada@example.com'"))
        }

    @Test
    fun `what was typed for a row that is gone is still there to copy`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            val row = open("customers", place = 9, saved = saved)
            row.startEditing()
            row.type("name", "Ada")
            shop.run("DELETE FROM customers WHERE id = 10")

            val again = open("customers", place = 9, saved = saved.copy())

            again.uiState.reach { it == RowUiState.Gone(mapOf("name" to FieldDraft.Text("Ada"))) }
        }

    @Test
    fun `a value too long to keep says so, and nothing typed after it is lost`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            val row = open("customers", place = 0, saved = saved)
            row.startEditing()
            row.type("name", "long ".repeat(100_000))
            row.type("email", "ada@example.com")
            assertEquals(500_000, (row.editing { true }.field("name").draft as FieldDraft.Text).text.length)

            val state = open("customers", place = 0, saved = saved.copy()).editing { true }

            assertTrue(state.field("name").wasDropped)
            assertNull(state.field("name").draft)
            assertEquals(FieldDraft.Text("ada@example.com"), state.field("email").draft)
        }

    @Test
    fun `a new row nobody knows was saved is not saved again without a question`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            open("customers", place = null, saved = saved).run {
                editing { true }
                type("name", "Ada")
            }
            // The app ended before the answer came.
            shop.run("INSERT INTO customers (name) VALUES ('Ada')")
            val row = open("customers", place = null, saved = saved.copy().also { it["is_sent"] = true })

            assertEquals(FieldDraft.Text("Ada"), row.editing { it.isUnsure }.field("name").draft)
            row.save()
            row.editing { it.step == SaveStep.AskingAgain }
            assertEquals(1, shop.read("SELECT id FROM customers WHERE name = 'Ada'").size)

            row.dismissStep()
            assertTrue("it is no more known than before", row.editing { it.step == null }.isUnsure)
            row.save()
            row.confirmSave()
            row.uiState.reach { it == RowUiState.Done }
            assertEquals(2, shop.read("SELECT id FROM customers WHERE name = 'Ada'").size)
        }

    @Test
    fun `a save that is stopped as it goes through is still shown as saved`() =
        runBlocking<Unit> {
            val row = open("customers", place = null)
            row.editing { true }
            row.type("name", "Ada")
            // The table is told once the row is written, before the form has the answer.
            val stopping =
                launch(Dispatchers.Unconfined) {
                    changes.of(address("customers")).first()
                    row.stopSaving()
                }

            row.save()

            stopping.join()
            row.uiState.reach { it == RowUiState.Done }
            assertEquals(1, shop.read("SELECT id FROM customers WHERE name = 'Ada'").size)
        }

    @Test
    fun `a change whose answer was lost shows by the row whether it was saved`() =
        runBlocking<Unit> {
            val saved = SavedStateHandle()
            val row = open("customers", place = 0, saved = saved)
            row.startEditing()
            row.type("name", "Ada")
            val sent = saved.copy().also { it["is_sent"] = true }

            val notSaved = open("customers", place = 0, saved = sent.copy()).editing { true }
            assertEquals(FieldDraft.Text("Ada"), notSaved.field("name").draft)
            assertFalse(notSaved.isUnsure)

            shop.run("UPDATE customers SET name = 'Ada' WHERE id = 1")
            assertEquals("Ada", open("customers", place = 0, saved = sent.copy()).view().text("name"))
        }

    @Test
    fun `a save goes to the connection that is open now`() =
        runBlocking<Unit> {
            val row = open("customers", place = 0)
            row.startEditing()
            row.type("name", "Ada")
            shop.sessions.disconnect(shop.connectionId)

            row.save()

            assertEquals("Ada", row.view().text("name"))
        }

    @Test
    fun `a delete goes to the connection that is open now`() =
        runBlocking<Unit> {
            val row = open("orders", place = 1)
            row.view()
            shop.sessions.disconnect(shop.connectionId)
            row.askToDelete()
            row.view { it.delete is SaveStep.Asking }
            shop.sessions.disconnect(shop.connectionId)

            row.confirmDelete()

            row.uiState.reach { it == RowUiState.Done }
            assertEquals(listOf("9.5", "3.25"), shop.read("SELECT total FROM orders ORDER BY customer_id"))
        }

    @Test
    fun `a delete stopped while it connects deletes nothing`() =
        runBlocking<Unit> {
            val row = open("orders", place = 1)
            row.view()
            row.askToDelete()
            row.view { it.delete is SaveStep.Asking }
            val isBack = CompletableDeferred<Unit>()
            shop.beforeConnect = isBack::await
            shop.sessions.disconnect(shop.connectionId)

            row.confirmDelete()
            row.view { it.delete == SaveStep.Saving }
            row.stopSaving()

            row.view { it.delete == null }
            isBack.complete(Unit)
            shop.sessions.connect(shop.connectionId)
            assertEquals(3, shop.read("SELECT total FROM orders").size)
        }

    @Test
    fun `a save that is stopped says only that, and keeps what was typed`() =
        runBlocking<Unit> {
            shop.slowDown("UPDATE ON customers")
            val row = open("customers", place = 0)
            row.startEditing()
            row.type("name", "Ada")

            row.save()
            shop.waitForWrite()
            row.stopSaving()

            val state = row.editing { it.step == SaveStep.Stopped }
            assertEquals(FieldDraft.Text("Ada"), state.field("name").draft)
            assertFalse(state.isUnsure)
            assertEquals(listOf("Customer 1"), shop.read("SELECT name FROM customers WHERE id = 1"))
        }

    @Test
    fun `a row that was saved says so when it can't be read again`() =
        runBlocking<Unit> {
            val row = open("customers", place = 0)
            row.startEditing()
            row.type("name", "Ada")
            // The table is told once the row is written, before the form has the answer.
            val losing =
                launch(Dispatchers.Unconfined) {
                    changes.of(address("customers")).first()
                    shop.beforeConnect = { throw TableProException.timedOut() }
                    runBlocking { shop.sessions.disconnect(shop.connectionId) }
                }

            row.save()

            losing.join()
            assertTrue((row.uiState.reach { it is RowUiState.Failed } as RowUiState.Failed).wasSaved)
            shop.beforeConnect = { throw TableProException.cancelled() }
            row.retry()
            row.uiState.reach { it is RowUiState.Failed && it.error.isCancelled && it.wasSaved }
            shop.beforeConnect = {}
            row.retry()
            assertEquals("Ada", row.view().text("name"))
        }

    @Test
    fun `a new row says which columns it can't do without`() =
        runBlocking<Unit> {
            val fields = open("customers", place = null).editing { true }.fields

            assertEquals(listOf("name"), fields.filter { it.isRequired }.map { it.name })
        }

    /** What Android gives back after it ended the process. */
    private fun SavedStateHandle.copy() = SavedStateHandle(keys().associateWith { get<Any?>(it) })

    private fun address(name: String) = TableAddress(shop.connectionId, database = null, schema = null, name)

    private fun open(
        name: String,
        place: Int?,
        view: PageView = PageView(),
        saved: SavedStateHandle = SavedStateHandle(),
    ) = RowViewModel(
        RowAddress(address(name), sourceId = null, view, place),
        saved,
        shop.sessions,
        RowSources(),
        shop.saves(changes),
    ).also(opened::add)

    private suspend fun RowViewModel.view(isIt: (RowUiState.Viewing) -> Boolean = { true }) =
        uiState.reach { it is RowUiState.Viewing && isIt(it) } as RowUiState.Viewing

    private suspend fun RowViewModel.editing(isIt: (RowUiState.Editing) -> Boolean) =
        uiState.reach { it is RowUiState.Editing && isIt(it) } as RowUiState.Editing

    private suspend fun RowViewModel.startEditing(): RowUiState.Editing {
        view()
        edit()
        return editing { true }
    }

    private suspend fun RowViewModel.column(name: String) = editing { true }.field(name).column

    private suspend fun RowViewModel.type(
        name: String,
        text: String,
    ) = change(column(name), FieldDraft.Text(text))

    private fun RowUiState.Editing.field(name: String) = fields.single { it.name == name }

    private fun RowUiState.Viewing.text(name: String) =
        (fields.single { it.name == name }.value as? FieldValue.Text)?.text

    private val RowField.isCut get() = (value as FieldValue.Text).isCut
}
