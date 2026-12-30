package app.tablepro.query

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.SoftwareKeyboardController
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.test.withKeysDown
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.emptyPreferences
import androidx.lifecycle.SavedStateHandle
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.Place
import app.tablepro.ffi.SafeModeTag
import app.tablepro.model.browse.end
import app.tablepro.model.query.ENDLESS
import app.tablepro.model.query.NotificationsAskedViewModel
import app.tablepro.model.query.QueryViewModel
import app.tablepro.model.query.Shop
import app.tablepro.model.query.TransactionState
import app.tablepro.model.query.TransactionViewModel
import app.tablepro.theme.TableProTheme
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class QueryScreenTest {
    @get:Rule(order = 0)
    val shop = Shop()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private val query by lazy { QueryViewModel(shop.key("a"), shop.loaded, shop.sessions, shop.queries) }
    private val transactions by lazy { TransactionViewModel(shop.key("a"), shop.sessions, shop.queries) }
    private val asked by lazy { NotificationsAskedViewModel(NoSettings) }
    private val opened = mutableListOf<String>()
    private val keyboard = Keyboard()

    @After
    fun end() = listOf(query, transactions, asked).forEach { it.end() }

    @Test
    fun `Run sends the statement at the caret and opens its rows`() {
        show()
        write("SELECT 1;\nSELECT id FROM orders")

        compose.onNodeWithText("Run").performClick()

        waitForResults(1)
        assertEquals(listOf(3L), results().rows.map { it.count })
    }

    @Test
    fun `the keyboard makes room for rows, and stays for an error to be put right`() {
        show()
        write("SELEC 1")
        compose.onNodeWithText("Run").performClick()
        waitFor("Close")
        assertEquals(0, keyboard.hidden)

        compose.onNodeWithTag(SQL_FIELD).performTextReplacement("SELECT 1")
        compose.onNodeWithText("Run").performClick()

        waitForResults(1)
        assertEquals(1, keyboard.hidden)
    }

    @Test
    fun `the keys of a hardware keyboard run one statement or all of them`() {
        show()
        write("SELECT 1;\nSELECT 2")

        compose.onNodeWithTag(SQL_FIELD).performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Enter) } }
        waitForResults(1)
        assertEquals(1, results().rows.size)

        compose.onNodeWithTag(SQL_FIELD).performKeyInput {
            withKeysDown(listOf(Key.CtrlLeft, Key.ShiftLeft)) { pressKey(Key.Enter) }
        }
        waitForResults(2)
        assertEquals(2, results().rows.size)
    }

    @Test
    fun `an error stays until it is closed, and says what did not run`() {
        show()
        write("SELECT 1;\nSELEC 2;\nSELECT 3")

        runAll()
        waitFor("Error in statement 2 of 3")
        compose.onNodeWithText("1 statement after it was not run.", substring = true).assertExists()
        compose.onNodeWithText("Close").performClick()

        compose.onNodeWithText("Error in statement 2 of 3").assertDoesNotExist()
    }

    @Test
    fun `a change only says how many rows it was about`() {
        show()
        write("UPDATE orders SET total = 0 WHERE id < 3")

        compose.onNodeWithText("Run").performClick()

        waitFor("2 rows changed", substring = true)
        assertEquals(emptyList<String>(), opened)
    }

    @Test
    fun `Safe Mode asks by the name of the connection, and a no runs nothing`() {
        runBlocking { shop.safeMode(SafeModeTag.ALERT) }
        show()
        write("DROP TABLE orders")

        compose.onNodeWithText("Run").performClick()
        waitFor("Destroy data on Shop?")
        compose.onNodeWithText("Cancel").performClick()

        compose.onNodeWithText("Destroy data on Shop?").assertDoesNotExist()
        assertNull(
            shop
                .query()
                .state.value.results,
        )
    }

    @Test
    fun `Stop takes the place of Run while something runs`() {
        show()
        write("CREATE TEMP TABLE picked (id); $ENDLESS")

        runAll()
        waitFor("Stop")
        compose.onNodeWithText("Run").assertDoesNotExist()
        // Stopped before that, nothing has run and there is nothing to tell.
        compose.waitUntil("the first statement ended", WAIT) {
            compose.runOnIdle {
                shop
                    .query()
                    .state.value.results != null
            }
        }
        compose.onNodeWithText("Stop").performClick()

        waitFor("Stopped", substring = true)
        compose.onNodeWithText("Run").assertIsDisplayed()
    }

    @Test
    fun `an open transaction is ended by the person`() {
        show()
        write("BEGIN;\nUPDATE orders SET total = 0 WHERE id = 1")
        runAll()
        waitFor("1 row changed", substring = true)
        // The transaction is told of a moment before the run is over, and can't end until then.
        compose.waitUntil("Commit can be pressed", WAIT) {
            compose.onAllNodes(hasText("Commit") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }

        compose.onNodeWithText("Commit").performClick()

        compose.waitUntil("the transaction ended", WAIT) {
            compose.runOnIdle {
                shop
                    .query()
                    .state.value.transaction == TransactionState.None
            }
        }
        val endedAt = compose.mainClock.currentTime
        waitFor("Transaction committed")
        compose.onNodeWithText("Transaction open").assertDoesNotExist()
        val waited = compose.mainClock.currentTime - endedAt
        assertTrue("it waited $waited ms for the message before it", waited < 2_000)
    }

    @Test
    fun `there is nothing to run in an empty query`() {
        show()
        compose.onNodeWithText("Run").assertIsNotEnabled()
    }

    @Test
    fun `a draft comes back as it was left, and does not run`() {
        runBlocking { shop.queries.write(shop.key("a"), "SELECT 'left here'") }
        show()

        compose.onNodeWithTag(SQL_FIELD).assertTextContains("SELECT 'left here'")
        assertNull(
            shop
                .query()
                .state.value.running,
        )
        assertNull(
            shop
                .query()
                .state.value.results,
        )
    }

    private fun results() =
        checkNotNull(
            shop
                .query()
                .state.value.results,
        )

    private fun runAll() {
        compose.onNodeWithContentDescription("More ways to run").performClick()
        compose.onNodeWithText("Run all").performClick()
    }

    private fun write(text: String) = compose.onNodeWithTag(SQL_FIELD).performTextInput(text)

    private fun waitFor(
        text: String,
        substring: Boolean = false,
    ) = compose.waitUntil("$text is shown", WAIT) {
        compose.onAllNodesWithText(text, substring).fetchSemanticsNodes().isNotEmpty()
    }

    private fun waitForResults(times: Int) =
        compose.waitUntil("results are opened", WAIT) { compose.runOnIdle { opened.size == times } }

    private fun show() {
        // As the workspace does.
        shop.sessions.hold(shop.id)
        runBlocking { shop.sessions.connect(shop.id) }
        val text = QueryText(SavedStateHandle())
        compose.setContent {
            Themed {
                QueryScreen(
                    place = Place("Shop"),
                    database = null,
                    isWide = false,
                    onBack = {},
                    onShowResults = { opened += "results" },
                    areResultsShown = false,
                    viewModel = query,
                    transactions = transactions,
                    asked = asked,
                    text = text,
                )
            }
        }
        compose.waitUntil("the draft is read", WAIT) {
            compose.onAllNodes(hasText("Run")).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Composable
    private fun Themed(content: @Composable () -> Unit) =
        CompositionLocalProvider(LocalSoftwareKeyboardController provides keyboard) { TableProTheme { content() } }

    private class Keyboard : SoftwareKeyboardController {
        var hidden = 0

        override fun show() = Unit

        override fun hide() {
            hidden++
        }
    }

    private object NoSettings : DataStore<Preferences> {
        override val data: Flow<Preferences> = MutableStateFlow(emptyPreferences())

        override suspend fun updateData(transform: suspend (t: Preferences) -> Preferences) =
            transform(emptyPreferences())
    }

    private companion object {
        const val WAIT = 10_000L
    }
}
