package app.tablepro.grid

import androidx.compose.foundation.ScrollIndicatorState
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.nonInteractiveScrollbar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import app.tablepro.model.grid.GridCell
import kotlin.math.roundToInt

/** Where a grid is scrolled to and how large its text is. Cards use [list] too, so a switch stays at the same row. */
@Stable
class DataGridState internal constructor(
    val list: LazyListState,
    offset: Float,
    textScale: Float,
) {
    /** How far the columns after the key one are scrolled from the start. Read it only while drawing or placing. */
    internal var offset by mutableFloatStateOf(offset)
        private set

    private var layout by mutableStateOf<GridLayout?>(null)

    internal var textScale by mutableFloatStateOf(textScale)
        private set

    internal val maxOffset: Float get() = layout?.maxOffset ?: Float.POSITIVE_INFINITY

    internal val horizontal =
        ScrollableState { delta ->
            val before = this.offset
            this.offset = (before + delta).coerceIn(0f, maxOffset)
            this.offset - before
        }

    internal val horizontalIndicator =
        object : ScrollIndicatorState {
            override val scrollOffset get() = this@DataGridState.offset.roundToInt()
            override val contentSize get() = layout?.contentWidth ?: Int.MAX_VALUE
            override val viewportSize get() = layout?.viewport ?: 0
        }

    internal fun fit(layout: GridLayout) {
        this.layout = layout
        offset = offset.coerceIn(0f, maxOffset)
    }

    internal fun zoomTo(scale: Float) {
        // In steps, because every size lays the columns out anew.
        textScale = ((scale * 10).roundToInt() / 10f).coerceIn(MIN_TEXT_SCALE, MAX_TEXT_SCALE)
    }

    /** Scrolls no further than it takes to see [cell]. */
    internal suspend fun reveal(
        cell: GridCell,
        layout: GridLayout,
    ) {
        val info = list.layoutInfo
        val shown = info.visibleItemsInfo.find { it.index == cell.row }
        val end = info.viewportEndOffset - info.afterContentPadding
        when {
            shown != null && shown.offset >= 0 && shown.offset + shown.size <= end -> Unit
            cell.row <= list.firstVisibleItemIndex -> list.scrollToItem(cell.row)
            else -> list.scrollToItem(cell.row, (info.visibleItemsInfo.firstOrNull()?.size ?: 0) - end)
        }
        val place = layout.placeOf(cell.column) ?: return
        if (place == 0 && layout.hasKey) return
        offset = layout.offsetToSee(place, offset)
    }

    internal companion object {
        const val MIN_TEXT_SCALE = 0.7f
        const val MAX_TEXT_SCALE = 2f

        fun saver(list: LazyListState): Saver<DataGridState, FloatArray> =
            Saver(
                save = { floatArrayOf(it.offset, it.textScale) },
                restore = { DataGridState(list, it[0], it[1]) },
            )
    }
}

@Composable
fun rememberDataGridState(list: LazyListState = rememberLazyListState()): DataGridState =
    rememberSaveable(list, saver = DataGridState.saver(list)) { DataGridState(list, offset = 0f, textScale = 1f) }

/** Begins at the top again when [rows] are other ones than before, such as the next page. The columns stay in place. */
@Composable
internal fun StartAtTop(
    state: DataGridState,
    rows: String,
) {
    var shown by rememberSaveable { mutableStateOf(rows) }
    if (shown == rows) return
    SideEffect {
        shown = rows
        state.list.requestScrollToItem(0)
    }
}

/** Where in [list] the person is, which no row number says in passing. */
@Composable
internal fun Modifier.rowScrollbar(list: LazyListState): Modifier =
    list.scrollIndicatorState?.let { nonInteractiveScrollbar(it, Orientation.Vertical) } ?: this
