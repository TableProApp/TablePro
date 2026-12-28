package app.tablepro.model.query

import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.browse.RowSources
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Rule
import org.junit.Test

class ResultsViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    @Test
    fun `the rows of one result have one id, however often one of them is opened`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1; SELECT 2")
                val page = main.owns(ResultsViewModel(key("a"), queries, RowSources()))
                val (first, second) = checkNotNull(page.query.value.results).rows

                assertEquals(page.sourceOf(first.rows), page.sourceOf(first.rows))
                assertNotEquals(page.sourceOf(first.rows), page.sourceOf(second.rows))
            }
        }
}
