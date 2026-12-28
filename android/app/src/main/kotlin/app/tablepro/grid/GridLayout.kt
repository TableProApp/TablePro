package app.tablepro.grid

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.ffi.ValueKind
import app.tablepro.model.grid.GridColumn

/** What every row of a grid draws with. */
@Immutable
internal data class GridStyle(
    val text: TextStyle,
    val header: TextStyle,
    val headerType: TextStyle,
    val missing: Color,
    val ground: Color,
    val selected: Color,
    val onSelected: Color,
    val line: Color,
    val current: Color,
    val padding: Int,
    val rowHeight: Int,
    val hairline: Int,
    val focusStroke: Float,
    val minColumn: Int,
    val maxColumn: Int,
    val sortIcon: Int,
    val nullWord: String,
    val unreadableWord: String,
) {
    /** A value that is not there is a word in a style of its own, so it reads as neither a text nor a blank. */
    val missingText = text.copy(color = missing, fontStyle = FontStyle.Italic)
}

@Composable
internal fun rememberGridStyle(
    textScale: Float,
    measurer: TextMeasurer,
): GridStyle {
    val density = LocalDensity.current
    val colors = MaterialTheme.colorScheme
    val typography = MaterialTheme.typography
    val nullWord = stringResource(R.string.grid_null)
    val unreadableWord = stringResource(R.string.grid_unreadable)
    return remember(density, colors, typography, textScale, measurer, nullWord, unreadableWord) {
        with(density) {
            val text =
                typography.bodyMedium.scaled(textScale).copy(
                    color = colors.onSurface,
                    fontFamily = FontFamily.Monospace,
                    textDirection = TextDirection.Content,
                )
            val textHeight = measurer.measure("Ag", text).size.height
            val sizes = textScale * fontScale
            GridStyle(
                text = text,
                header = typography.labelLarge.scaled(textScale).copy(color = colors.onSurface),
                headerType = typography.labelSmall.scaled(textScale).copy(color = colors.onSurfaceVariant),
                missing = colors.onSurfaceVariant,
                ground = colors.surface,
                selected = colors.secondaryContainer,
                onSelected = colors.onSecondaryContainer,
                line = colors.outlineVariant,
                current = colors.primary,
                padding = 12.dp.roundToPx(),
                rowHeight = maxOf(48.dp.roundToPx(), textHeight + 16.dp.roundToPx()),
                hairline = 1.dp.roundToPx().coerceAtLeast(1),
                focusStroke = 2.dp.toPx(),
                minColumn = (72 * sizes).dp.roundToPx(),
                maxColumn = (320 * sizes).dp.roundToPx(),
                sortIcon = 18.dp.roundToPx(),
                nullWord = nullWord,
                unreadableWord = unreadableWord,
            )
        }
    }
}

private fun TextStyle.scaled(scale: Float) = copy(fontSize = fontSize * scale, lineHeight = lineHeight * scale)

/**
 * Where the columns are, in pixels from the start edge. A place is a column's position on the screen. The first one is
 * the key when there is one: it stays, and the others scroll behind it, so their starts are counted from its end.
 */
@Immutable
internal class GridLayout(
    val columns: List<GridColumn>,
    val hasKey: Boolean,
    private val widths: IntArray,
    gridWidth: Int,
) {
    private val firstScrolling = if (hasKey) 1 else 0
    private val starts = IntArray(widths.size)

    val keyWidth: Int = if (hasKey) widths.first() else 0

    /** How much of the scrolling columns shows at once. */
    val viewport: Int = (gridWidth - keyWidth).coerceAtLeast(0)
    val contentWidth: Int
    val maxOffset: Float get() = (contentWidth - viewport).coerceAtLeast(0).toFloat()

    init {
        var end = 0
        for (place in firstScrolling until widths.size) {
            starts[place] = end
            end += widths[place]
        }
        contentWidth = end
    }

    fun width(place: Int) = widths[place]

    fun start(place: Int) = starts[place]

    fun placeOf(column: Int): Int? = columns.indexOfFirst { it.index == column }.takeIf { it >= 0 }

    /** The scrolling places that show at [offset]. */
    fun visible(offset: Float): IntRange {
        if (contentWidth == 0) return IntRange.EMPTY
        val first = scrollingAt(offset)
        var last = first
        while (last < widths.lastIndex && starts[last + 1] < offset + viewport) last += 1
        return first..last
    }

    /** The place under [x], counted from the start edge. Null in the empty room after the last column. */
    fun placeAt(
        x: Float,
        offset: Float,
    ): Int? {
        if (hasKey && x < keyWidth) return 0
        val content = x - keyWidth + offset
        return if (content < 0 || content >= contentWidth) null else scrollingAt(content)
    }

    /** The closest to [offset] that shows the whole column, or its start when it is wider than the screen. */
    fun offsetToSee(
        place: Int,
        offset: Float,
    ): Float {
        val start = starts[place].toFloat()
        return offset.coerceAtLeast(start + widths[place] - viewport).coerceAtMost(start)
    }

    private fun scrollingAt(content: Float): Int {
        val found = starts.binarySearch(content.toInt(), firstScrolling, starts.size)
        return if (found >= 0) found else (-found - 2).coerceIn(firstScrolling, widths.lastIndex)
    }

    companion object {
        /** As wide as the header or the longest of the first values. The key leaves most of [gridWidth] to the others. */
        fun of(
            columns: List<GridColumn>,
            hasKey: Boolean,
            style: GridStyle,
            measurer: TextMeasurer,
            gridWidth: Int,
        ): GridLayout {
            val widths =
                IntArray(columns.size) { place ->
                    val column = columns[place]
                    val header = measurer.measure(column.name, style.header, maxLines = 1).size.width + style.sortIcon
                    val type = measurer.measure(column.typeName, style.headerType, maxLines = 1).size.width
                    val value = measurer.measure(column.sample, style.text, maxLines = 1, softWrap = false).size.width
                    (maxOf(header, type, value) + 2 * style.padding).coerceIn(style.minColumn, style.maxColumn)
                }
            if (hasKey) widths[0] = widths[0].coerceAtMost((gridWidth * MAX_KEY_SHARE).toInt())
            return GridLayout(columns, hasKey, widths, gridWidth)
        }

        private const val MAX_KEY_SHARE = 0.4f
    }
}

/** Numbers line up on their last digit. */
internal val ValueKind.isNumber: Boolean
    get() =
        when (this) {
            ValueKind.INTEGER,
            ValueKind.UNSIGNED_INTEGER,
            ValueKind.WIDE_INTEGER,
            ValueKind.FLOAT,
            ValueKind.DECIMAL,
            -> true

            else -> false
        }
