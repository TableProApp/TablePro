package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.MainDispatcherRule
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test

class ObjectsViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    private val objects by lazy { ObjectsViewModel(shop.connectionId, SavedStateHandle(), shop.sessions) }

    @After
    fun end() = objects.end()

    @Test
    fun `a database's objects come in sections by kind`() =
        runBlocking<Unit> {
            val state = objects.uiState.reach { it.list is ObjectList.Loaded }

            val list = state.list as ObjectList.Loaded
            assertEquals(
                listOf(
                    ObjectKindTag.TABLE to listOf("customers", "notes", "orders"),
                    ObjectKindTag.VIEW to listOf("big_orders"),
                    ObjectKindTag.TRIGGER to listOf("keep_notes"),
                ),
                list.sections.map { section -> section.kind to section.objects.map { it.name } },
            )
            assertFalse(list.isEmpty)
            assertNull("a file has no other database", state.databases)
        }

    @Test
    fun `a search leaves out what does not match, and says how many there are without it`() =
        runBlocking<Unit> {
            objects.uiState.reach { it.list is ObjectList.Loaded }

            objects.search("ORD")
            val found = objects.uiState.reach { it.search == "ORD" }.list as ObjectList.Loaded
            objects.search("nothing like it")
            val none = objects.uiState.reach { it.search.startsWith("nothing") }.list as ObjectList.Loaded

            assertEquals(listOf("orders", "big_orders"), found.sections.flatMap { it.objects }.map { it.name })
            assertEquals(emptyList<ObjectSection>(), none.sections)
            assertFalse(none.isEmpty)
        }

    @Test
    fun `a refresh finds a table made elsewhere`() =
        runBlocking<Unit> {
            objects.uiState.reach { it.list is ObjectList.Loaded }
            shop.run("CREATE TABLE refunds (id INTEGER PRIMARY KEY)")

            objects.refresh()

            objects.uiState.reach { state ->
                val list = state.list as? ObjectList.Loaded
                list?.sections?.any { section -> section.objects.any { it.name == "refunds" } } == true
            }
        }

    @Test
    fun `a query begins in the picked database, and the one the connection was saved with needs no name`() {
        val apart = ObjectsUiState(databases = Places(listOf("shop", "archive"), 0, "archive"), savedDatabase = "shop")
        assertEquals("archive", apart.queryDatabase)
        assertEquals("archive", apart.sessionDatabase)

        val saved = apart.copy(databases = Places(listOf("shop", "archive"), 0, "shop"))
        assertNull(saved.queryDatabase)
        assertNull(saved.sessionDatabase)
    }

    @Test
    fun `databases that are schemas share the connection's session`() {
        val picked = ObjectsUiState(databases = Places(listOf("shop"), 0, "shop"), databasesAreSchemas = true)

        assertEquals("shop", picked.queryDatabase)
        assertNull(picked.sessionDatabase)
    }
}
