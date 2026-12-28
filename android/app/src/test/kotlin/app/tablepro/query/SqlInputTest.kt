package app.tablepro.query

import android.text.InputType
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextRange
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.interop.SqlSyntax
import app.tablepro.interop.hostCore
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith

/** What keyboards send, through the connection Android gives them, with the colors on. */
@RunWith(AndroidJUnit4::class)
class SqlInputTest {
    @get:Rule(order = 0)
    val folder = TemporaryFolder()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private val field = TextFieldState("SELECT * FROM cities WHERE name = '' AND id > 10;", TextRange(CARET))
    private val colored = mutableListOf<String>()
    private lateinit var view: View
    private lateinit var keyboard: InputConnection
    private val told = EditorInfo()

    @Before
    fun open() {
        // It loads the library the colors come from.
        hostCore(folder.newFolder())
        val syntax = SqlSyntax("postgres")
        val reader =
            SqlReader(
                tokens = { text ->
                    colored += text.toString()
                    syntax.tokens(text.toString())
                },
                statementAt = { text, _ -> TextRange(0, text.length) },
            )
        compose.setContent {
            view = LocalView.current
            TableProTheme { SqlField(field, reader) }
        }
        compose.onNodeWithTag(SQL_FIELD).requestFocus()
        compose.runOnIdle { keyboard = checkNotNull(view.onCreateInputConnection(told)) }
        colored.clear()
    }

    @Test
    fun `the keyboard is told to correct and capitalize nothing`() {
        val corrections =
            InputType.TYPE_TEXT_FLAG_AUTO_CORRECT or InputType.TYPE_TEXT_FLAG_AUTO_COMPLETE or
                InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_CAP_WORDS

        assertEquals(0, told.inputType and corrections)
        assertNotEquals(0, told.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
        assertNotEquals(0, told.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE)
        assertEquals(InputType.TYPE_TEXT_VARIATION_URI, told.inputType and InputType.TYPE_MASK_VARIATION)
    }

    @Test
    fun `Vietnamese typed as Telex arrives whole`() {
        composing("t", "ti", "tie", "tiê", "tiên", "tiến")
        type("tiến ")
        composing("s", "si", "sĩ")
        finish()

        assertName("tiến sĩ")
    }

    @Test
    fun `Chinese typed as pinyin arrives whole`() {
        composing("n", "ni", "ni h", "ni ha", "ni hao")
        type("你好")
        composing("s", "sh", "shi", "shi jie")
        type("世界")

        assertName("你好世界")
    }

    @Test
    fun `Korean syllables grow in place`() {
        composing("ㅎ", "하", "한")
        type("한")
        composing("ㄱ", "그", "글")
        finish()

        assertName("한글")
    }

    @Test
    fun `a word that is composed again is replaced, not doubled`() {
        type("hanoi")
        send {
            setComposingRegion(CARET, CARET + 5)
            setComposingText("Hà Nội", 1)
        }
        finish()

        assertName("Hà Nội")
    }

    @Test
    fun `deleting while composing takes one character at a time`() {
        composing("việt", "việ", "vi")
        finish()
        send { deleteSurroundingText(1, 0) }

        assertName("v")
    }

    @Test
    fun `the colors wait for the keyboard to finish a word`() {
        composing("p", "pa", "par")
        compose.waitForIdle()
        assertTrue("$colored", colored.isEmpty())
        assertNotNull(field.composition)

        finish()

        assertNull(field.composition)
        assertEquals(listOf(field.text.toString()), colored)
    }

    @Test
    fun `a new line keeps the indent, whichever way the keyboard sends it`() {
        send { setSelection(0, 0) }
        type("  WITH a AS (")
        type("\n")
        composing("s", "se")
        finish()

        assertEquals("  WITH a AS (\n  se", field.text.take(18).toString())
        assertEquals(TextRange(18), field.selection)
    }

    private fun composing(vararg steps: String) = steps.forEach { send { setComposingText(it, 1) } }

    private fun type(text: String) = send { commitText(text, 1) }

    private fun finish() = send { finishComposingText() }

    /** A keyboard puts what belongs together in a batch, and reads the text back in between. */
    private fun send(edit: InputConnection.() -> Unit) {
        compose.runOnIdle {
            keyboard.beginBatchEdit()
            keyboard.edit()
            keyboard.endBatchEdit()
            assertEquals(
                field.text.take(field.selection.min).toString(),
                keyboard.getTextBeforeCursor(1000, 0).toString(),
            )
        }
        compose.waitForIdle()
    }

    private fun assertName(name: String) {
        assertEquals("SELECT * FROM cities WHERE name = '$name' AND id > 10;", field.text.toString())
        assertEquals(TextRange(CARET + name.length), field.selection)
    }

    private companion object {
        /** Between the quotes. */
        const val CARET = 35
    }
}
