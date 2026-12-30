package app.tablepro.common

import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.style.ResolvedTextDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DataTextTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `a date keeps its order in an app that reads from the right, and Arabic text reads its own way`() {
        compose.setContent {
            TableProTheme {
                CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Rtl) {
                    Text(DATE, style = LocalTextStyle.current.forData())
                    Text(ARABIC, style = LocalTextStyle.current.forData())
                }
            }
        }

        assertEquals(ResolvedTextDirection.Ltr, directionOf(DATE))
        assertEquals(ResolvedTextDirection.Rtl, directionOf(ARABIC))
    }

    private fun directionOf(text: String): ResolvedTextDirection {
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(text).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { getLayout ->
            assertTrue(getLayout(layouts))
        }
        return layouts.single().getParagraphDirection(0)
    }

    private companion object {
        const val DATE = "2026-12-01 08:17:00+00:00"
        const val ARABIC = "مرحبا"
    }
}
