package app.tablepro.grid

import android.content.res.Resources
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import app.tablepro.R
import app.tablepro.model.grid.CellContent
import app.tablepro.model.grid.GridCell
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSelection
import app.tablepro.model.grid.GridUiState

/** What the rows, the header and the input of one grid share. A new one takes its place when the columns move. */
@Stable
internal class GridScene(
    val grid: GridModel,
    val state: DataGridState,
    val layout: GridLayout,
    val style: GridStyle,
    private val measurer: TextMeasurer,
    private val resources: Resources,
    val layoutDirection: LayoutDirection,
    uiState: State<GridUiState>,
    selection: State<GridSelection>,
    hasFocus: State<Boolean>,
) {
    val uiState by uiState
    val selection by selection
    val hasFocus by hasFocus
    val isRtl: Boolean get() = layoutDirection == LayoutDirection.Rtl

    /** The row's current cell or the first one, for a command that names a row alone. */
    fun cellIn(row: Int): GridCell = GridCell(row, selection.current?.column ?: layout.columns.first().index)

    /** Null for a cell that has not been read. */
    fun measure(
        content: CellContent?,
        place: Int,
    ): TextLayoutResult? {
        val (text, style) =
            when (content) {
                null -> return null

                CellContent.Null -> style.nullWord to style.missingText

                CellContent.Unreadable -> style.unreadableWord to style.missingText

                // A value the core cut may still fit a column of narrow letters.
                is CellContent.Text -> (if (content.isCut) content.text + ELLIPSIS else content.text) to style.text
            }
        return measurer.measure(
            text = text,
            style = style,
            overflow = TextOverflow.Ellipsis,
            softWrap = false,
            maxLines = 1,
            constraints = Constraints(maxWidth = (layout.width(place) - 2 * this.style.padding).coerceAtLeast(1)),
        )
    }

    fun words(content: CellContent?): String =
        when (content) {
            null -> resources.getString(R.string.loading)
            CellContent.Null -> style.nullWord
            CellContent.Unreadable -> style.unreadableWord
            is CellContent.Text -> if (content.isCut) content.text + ELLIPSIS else content.text
        }

    fun describeCell(
        row: Int,
        place: Int,
    ): String {
        val column = layout.columns[place]
        val value = words(uiState.cells.row(row).cell(column.index))
        return resources.getString(R.string.grid_cell_in_row, row + 1, column.name, value)
    }

    /** The key and the first fields, for whoever asks about a row while its cells are only drawn. */
    fun describeRow(row: Int): String {
        val cells = uiState.cells.row(row)
        val fields =
            layout.columns.take(DESCRIBED_FIELDS).joinToString { column ->
                resources.getString(R.string.grid_field, column.name, words(cells.cell(column.index)))
            }
        return resources.getString(R.string.grid_row, row + 1, fields)
    }

    private companion object {
        const val ELLIPSIS = "…"
        const val DESCRIBED_FIELDS = 4
    }
}
