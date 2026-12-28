package app.tablepro.query

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.interop.SyntaxTokens
import kotlinx.coroutines.flow.collectLatest

/** What the field asks about its text. Neither answer has to come before the next edit. */
class SqlReader(
    val tokens: suspend (CharSequence) -> SyntaxTokens?,
    /** What Run would send with the caret there. */
    val statementAt: suspend (text: CharSequence, caret: Int) -> TextRange?,
)

/** Where SQL is written. A band is behind the statement Run would send, and [error] has a line under it. */
@Composable
internal fun SqlField(
    field: TextFieldState,
    reader: SqlReader,
    modifier: Modifier = Modifier,
    error: TextRange? = null,
) {
    val isDark = isSystemInDarkTheme()
    val colors = remember(field, isDark) { SqlColors(if (isDark) DarkSql else LightSql) }
    val currentReader by rememberUpdatedState(reader)
    var statement by remember(field) { mutableStateOf<TextRange?>(null) }
    LaunchedEffect(field, colors) {
        snapshotFlow { field.text to (field.composition == null) }.collectLatest { (text, isSettled) ->
            // While the keyboard is composing a word, its underline and these styles would get in each other's way.
            if (isSettled && text.length <= SqlColors.MAX_COLORED) {
                colors.paint(text, currentReader.tokens(text))
            }
        }
    }
    LaunchedEffect(field) {
        snapshotFlow { field.text to field.selection }.collectLatest { (text, selection) ->
            statement = if (selection.collapsed) currentReader.statementAt(text, selection.start) else null
        }
    }

    val scroll = rememberScrollState()
    val marks = remember(field) { SqlMarks(scroll) }
    val band = MaterialTheme.colorScheme.surfaceContainerHigh
    val wrong = MaterialTheme.colorScheme.error
    val label = stringResource(R.string.query_field)
    NoSuggestions {
        BasicTextField(
            state = field,
            modifier = modifier.semantics { contentDescription = label }.testTag(SQL_FIELD),
            inputTransformation = KeepIndent,
            outputTransformation = colors,
            textStyle =
                MaterialTheme.typography.bodyLarge.copy(
                    color = MaterialTheme.colorScheme.onSurface,
                    fontFamily = FontFamily.Monospace,
                    textDirection = TextDirection.Ltr,
                ),
            keyboardOptions =
                KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    // Gboard changes what it takes for a typo in any other type, even a column's name.
                    keyboardType = KeyboardType.Uri,
                ),
            lineLimits = TextFieldLineLimits.MultiLine(),
            onTextLayout = { marks.layout = it },
            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
            scrollState = scroll,
            decorator = { content ->
                Box(
                    Modifier.padding(horizontal = 16.dp, vertical = 8.dp).drawBehind {
                        with(marks) {
                            statement?.let { drawBand(it, band) }
                            error?.let { drawLineUnder(it, wrong) }
                        }
                    },
                ) {
                    if (field.text.isEmpty()) {
                        Text(
                            stringResource(R.string.query_placeholder),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodyLarge,
                        )
                    }
                    content()
                }
            },
        )
    }
}

/** Draws behind the text by where the text field last laid it out. Everything is read while drawing. */
private class SqlMarks(
    private val scroll: ScrollState,
) {
    var layout by mutableStateOf<(() -> TextLayoutResult?)?>(null)

    fun DrawScope.drawBand(
        range: TextRange,
        color: Color,
    ) {
        val (layout, shown) = visible(range) ?: return
        val top = layout.getLineTop(layout.getLineForOffset(shown.min)) - scroll.value
        val bottom = layout.getLineBottom(layout.getLineForOffset(shown.max)) - scroll.value
        val side = 16.dp.toPx()
        clipRect(left = -side, right = size.width + side) {
            drawRect(color, Offset(-side, top), Size(size.width + 2 * side, bottom - top))
        }
    }

    fun DrawScope.drawLineUnder(
        range: TextRange,
        color: Color,
    ) {
        val (layout, shown) = visible(range) ?: return
        val line = layout.getLineForOffset(shown.min)
        val start = layout.getHorizontalPosition(shown.min, usePrimaryDirection = true)
        val end =
            if (layout.getLineForOffset(shown.max) == line) {
                layout.getHorizontalPosition(shown.max, usePrimaryDirection = true)
            } else {
                layout.getLineRight(line)
            }
        val y = layout.getLineBottom(line) - scroll.value
        clipRect {
            drawLine(
                color,
                Offset(start, y),
                Offset(maxOf(end, start + 8.dp.toPx()), y),
                strokeWidth = 2.dp.toPx(),
            )
        }
    }

    /** The text can be shorter than what was asked about. */
    private fun visible(range: TextRange): Pair<TextLayoutResult, TextRange>? {
        val layout = layout?.invoke() ?: return null
        val length = layout.layoutInput.text.length
        if (range.min > length) return null
        return layout to TextRange(range.min, range.max.coerceAtMost(length))
    }
}

internal const val SQL_FIELD = "sql"
