package app.tablepro.navigation

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.ui.NavDisplay
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
class PanesTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    @Config(qualifiers = "w1000dp-h700dp")
    fun `a wide window has both pages and leaves the field alone`() {
        compose.setContent { Pages() }

        compose.onNodeWithText("Nothing open").assertIsDisplayed()
        compose.onNode(hasSetTextAction()).assertIsNotFocused()
    }

    @Test
    @Config(qualifiers = "w1000dp-h700dp")
    fun `pages beside a rail come to rest`() {
        compose.setContent {
            Box(Modifier.padding(start = 96.dp)) { Pages { Box(Modifier.fillMaxSize().clearOnlyOfItsOwnEdges()) } }
        }

        // This gives up on a window that never stops drawing.
        compose.waitForIdle()

        compose.onNodeWithText("Nothing open").assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = "w1280dp-h800dp")
    fun `results are under the editor, as wide, and leave it on the way back`() {
        val open = mutableStateListOf(QueryList, Query("a"), Results("a"))
        lateinit var back: OnBackPressedDispatcher
        compose.setContent {
            back = checkNotNull(LocalOnBackPressedDispatcherOwner.current).onBackPressedDispatcher
            val panes = Panes("test")
            NavDisplay(
                backStack = open,
                onBack = { open.removeAt(open.lastIndex) },
                sceneStrategies = listOf(rememberPanes(stacks = true)),
                entryProvider = { key ->
                    val pane =
                        when (key) {
                            is QueryList -> panes.list {}
                            is Query -> panes.detail()
                            else -> panes.extra()
                        }
                    NavEntry(key, metadata = pane) { Box(Modifier.fillMaxSize().testTag("$key")) }
                },
            )
        }

        val editor = compose.onNodeWithTag("${Query("a")}").getUnclippedBoundsInRoot()
        val results = compose.onNodeWithTag("${Results("a")}").getUnclippedBoundsInRoot()
        assertTrue("$results is under $editor", results.top >= editor.bottom)
        assertEquals(1280.dp, results.width)

        compose.runOnUiThread { back.onBackPressed() }

        compose.runOnIdle { assertEquals(listOf(QueryList, Query("a")), open.toList()) }
    }

    @Composable
    private fun Pages(page: @Composable () -> Unit = { BasicTextField(rememberTextFieldState()) }) {
        NavDisplay(
            backStack = listOf<NavKey>(Connections),
            sceneStrategies = listOf(rememberPanes()),
            entryProvider = { key ->
                NavEntry(key, metadata = Panes("test").list { Text("Nothing open") }) { page() }
            },
        )
    }
}
