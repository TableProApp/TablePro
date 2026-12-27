package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.MainDispatcherRule
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
            assertEquals(5, list.total)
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
            assertEquals(5, none.total)
        }

    @Test
    fun `a refresh finds a table made elsewhere`() =
        runBlocking<Unit> {
            objects.uiState.reach { it.list is ObjectList.Loaded }
            shop.run("CREATE TABLE refunds (id INTEGER PRIMARY KEY)")

            objects.refresh()

            val list = objects.uiState.reach { (it.list as? ObjectList.Loaded)?.total == 6 }.list as ObjectList.Loaded
            assertTrue(
                list.sections
                    .first()
                    .objects
                    .any { it.name == "refunds" },
            )
        }
}
