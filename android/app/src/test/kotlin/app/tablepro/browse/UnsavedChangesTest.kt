package app.tablepro.browse

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.navigation.ObjectList
import app.tablepro.navigation.StoredKey
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class UnsavedChangesTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val taken = mutableListOf<Any>()
    private lateinit var unsaved: UnsavedChanges

    @Test
    fun `the question stays when the screen is turned, and still does what was asked`() {
        val exit = Exit.Open(ObjectList, StoredKey(database = null, "cart"))
        show()
        compose.runOnIdle { unsaved.leave(exit) }
        compose.onNodeWithText(QUESTION).assertIsDisplayed()

        turn()
        compose.onNodeWithText(QUESTION).assertIsDisplayed()
        assertEquals(emptyList<Any>(), taken)

        compose.onNodeWithText("Discard").performClick()
        compose.onNodeWithText(QUESTION).assertDoesNotExist()
        assertEquals(listOf<Any>("after the turn", exit), taken)
    }

    @Test
    fun `keep editing after a turn leaves nothing behind`() {
        show()
        compose.runOnIdle { unsaved.leave(Exit.Form) }
        turn()
        compose.onNodeWithText("Keep editing").performClick()
        compose.onNodeWithText(QUESTION).assertDoesNotExist()
        assertEquals(emptyList<Any>(), taken)
    }

    @Test
    fun `back to the row is done by the form that is on the screen after the turn`() {
        show()
        compose.runOnIdle { unsaved.leave(Exit.Form) }
        turn()
        compose.onNodeWithText("Discard").performClick()
        compose.waitForIdle()
        assertEquals(listOf<Any>("form after the turn"), taken)
    }

    private fun turn() {
        compose.activityRule.scenario.recreate()
        show("after the turn")
        compose.waitForIdle()
    }

    private fun show(screen: String = "before the turn") =
        compose.activityRule.scenario.onActivity { activity ->
            activity.setContent {
                TableProTheme {
                    unsaved =
                        rememberUnsavedChanges {
                            taken += screen
                            taken += it
                        }
                    SideEffect {
                        unsaved.hasChanges = true
                        unsaved.onDiscard = { taken += "form $screen" }
                    }
                    UnsavedChangesDialog(unsaved)
                }
            }
        }

    private companion object {
        const val QUESTION = "Discard changes to this row?"
    }
}
