@file:OptIn(ExperimentalTestApi::class)

package app.tablepro

import android.content.Context
import android.database.sqlite.SQLiteDatabase
import androidx.annotation.StringRes
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiSelector
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** The way through the whole app with a database file, on a phone or a tablet, with Android's own file picker. */
@RunWith(AndroidJUnit4::class)
class SqliteFlowTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
    private val name = "Shop ${System.currentTimeMillis()}"
    private val file = "${name.replace(' ', '-').lowercase()}.sqlite"

    @Before
    fun makeFile() {
        val made = File(checkNotNull(context.getExternalFilesDir(null)), file)
        SQLiteDatabase.openOrCreateDatabase(made, null).use { shop ->
            shop.execSQL("CREATE TABLE books (id INTEGER PRIMARY KEY, title TEXT)")
            shop.execSQL("INSERT INTO books (title) VALUES ('The Quiet Harbour'), ('Night Ferry')")
        }
        // Only the shell can write to Downloads on every Android, and SQLite makes files that only the app can read.
        check(made.setReadable(true, false))
        device.executeShellCommand("cp ${made.path} $DOWNLOADS/$file")
        SQLiteDatabase.deleteDatabase(made)
    }

    @After
    fun removeFile() {
        device.executeShellCommand("rm $DOWNLOADS/$file")
    }

    @Test
    fun a_picked_file_is_browsed_changed_queried_and_closed() {
        addConnection()
        click(label(R.string.open))

        click(hasText("books"))
        changeTitle()

        backToSections()
        click(label(R.string.query_new))
        run("SELECT upper(title) FROM books WHERE id = 1")
        await(anyText("THE LOUD HARBOUR"))

        backToSections()
        click(label(R.string.query_new))
        run(ENDLESS)
        click(label(R.string.stop))
        await(label(R.string.query_run))

        backToSections()
        click(label(R.string.workspace_history))
        await(anyText("upper(title)"))

        click(label(R.string.more_options))
        click(label(R.string.workspace_disconnect))
        await(label(R.string.connection_new))
        deleteConnection()
    }

    private fun addConnection() {
        click(label(R.string.connection_new))
        click(hasText("SQLite"))
        await(label(R.string.field_name) and hasSetTextAction()).performTextInput(name)
        await(label(R.string.file_choose)).performScrollTo().performClick()
        pickFile()
        await(hasText(file))
        click(label(R.string.save))
    }

    /** It opens at the last folder someone picked from, or at the newest files. */
    private fun pickFile() {
        // The picker loads its list again while it is open. These look for the item each time they touch it.
        val item = device.findObject(UiSelector().textStartsWith(file.take(SHOWN_OF_NAME)))
        if (!item.waitForExists(SHORT)) {
            device.findObject(UiSelector().description("Show roots")).click()
            device.findObject(UiSelector().text("Downloads")).click()
        }
        assertTrue("$file is not in the picker", item.waitForExists(LONG))
        item.click()
    }

    private fun changeTitle() {
        await(anyText("The Quiet Harbour") and hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)
        click(label(R.string.row_edit))
        await(hasText("The Quiet Harbour") and hasSetTextAction()).performTextReplacement("The Loud Harbour")
        click(label(R.string.save))
        await(label(R.string.row_edit))
        await(anyText("The Loud Harbour"))
    }

    private fun run(sql: String) {
        await(label(R.string.query_field)).performTextInput(sql)
        click(label(R.string.query_run))
    }

    private fun deleteConnection() {
        click(hasContentDescription(context.getString(R.string.options_for, name)))
        click(label(R.string.delete))
        click(hasText(context.resources.getQuantityString(R.plurals.delete_connections_action, 1)))
        compose.waitUntilDoesNotExist(hasText(name), LONG)
    }

    /** On a phone the sections and their button are only on the pages that list something. */
    private fun backToSections() {
        compose.waitForIdle()
        while (compose.onAllNodes(label(R.string.query_new)).fetchSemanticsNodes().isEmpty()) {
            device.pressBack()
            compose.waitForIdle()
        }
    }

    private fun click(matcher: SemanticsMatcher) {
        await(matcher and hasClickAction()).performClick()
    }

    /** The first of them: a button of a message can have the words of a button on the page. */
    private fun await(matcher: SemanticsMatcher) =
        compose.run {
            waitUntilAtLeastOneExists(matcher, LONG)
            onAllNodes(matcher).onFirst()
        }

    private fun label(
        @StringRes words: Int,
    ) = context.getString(words).let { hasText(it) or hasContentDescription(it) }

    /** Cards have the text of a cell, and a grid says it with the names of the row and the column. */
    private fun anyText(part: String) = hasText(part, substring = true) or hasContentDescription(part, substring = true)

    private companion object {
        const val DOWNLOADS = "/sdcard/Download"
        const val SHORT = 5_000L
        const val LONG = 30_000L

        // The picker cuts a long name.
        const val SHOWN_OF_NAME = 9
        const val ENDLESS = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n"
    }
}
