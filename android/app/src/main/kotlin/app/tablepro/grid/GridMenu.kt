package app.tablepro.grid

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.round
import app.tablepro.R
import app.tablepro.model.grid.GridCell

/** Where the menu of [cell] opens, in the grid's own pixels. */
@Immutable
internal data class CellMenu(
    val cell: GridCell,
    val at: Offset,
)

/** What a right-click offers. Everything in it is also on the row's page or in the selection bar. */
@Composable
internal fun GridCellMenu(
    menu: CellMenu?,
    scene: GridScene,
    copier: Copier,
    onOpenRow: (Int) -> Unit,
    onClose: () -> Unit,
    rowMenu: (@Composable (row: Int, close: () -> Unit) -> Unit)?,
    modifier: Modifier = Modifier,
) {
    if (menu == null) return
    var picksFormat by remember(menu) { mutableStateOf(false) }
    val row = menu.cell.row
    val rows =
        scene.selection.rows
            .takeIf { row in it }
            ?.sorted() ?: listOf(row)
    Box(modifier.absoluteOffset { menu.at.round() }) {
        DropdownMenu(expanded = true, onDismissRequest = onClose) {
            if (picksFormat) {
                CopyFormatItems { format ->
                    onClose()
                    copier.copy { scene.grid.copyRows(rows, format) }
                }
                return@DropdownMenu
            }
            MenuItem(stringResource(R.string.grid_open_row), onClose) { onOpenRow(row) }
            MenuItem(stringResource(R.string.grid_copy_value), onClose) {
                copier.copy { scene.grid.copyCell(menu.cell) }
            }
            DropdownMenuItem(
                text = { Text(pluralStringResource(R.plurals.grid_copy_rows, rows.size, rows.size)) },
                onClick = { picksFormat = true },
            )
            val isPicked = row in scene.selection.rows
            MenuItem(
                stringResource(if (isPicked) R.string.grid_deselect_row else R.string.grid_select_row),
                onClose,
            ) { scene.grid.select { it.toggle(row) } }
            rowMenu?.invoke(row, onClose)
        }
    }
}

@Composable
private fun MenuItem(
    label: String,
    onClose: () -> Unit,
    onClick: () -> Unit,
) = DropdownMenuItem(
    text = { Text(label) },
    onClick = {
        onClose()
        onClick()
    },
)
