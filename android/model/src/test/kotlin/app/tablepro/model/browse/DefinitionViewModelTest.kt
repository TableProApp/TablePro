package app.tablepro.model.browse

import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.MainDispatcherRule
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class DefinitionViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    @Test
    fun `a trigger shows the statement that makes it`() =
        runBlocking<Unit> {
            val trigger = ObjectEntry(schema = null, name = "keep_notes", ObjectKindTag.TRIGGER, parentTable = "notes")
            val definition = DefinitionViewModel(shop.connectionId, database = null, trigger, shop.sessions)

            val state = definition.uiState.reach { it is DefinitionUiState.Loaded } as DefinitionUiState.Loaded

            definition.end()
            assertTrue(state.sql.orEmpty(), "keep_notes BEFORE DELETE ON notes" in state.sql.orEmpty())
        }
}
