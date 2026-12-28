package app.tablepro.grid

import androidx.compose.foundation.layout.Box
import androidx.compose.material3.DropdownMenu
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarAction
import app.tablepro.common.BarActions
import app.tablepro.common.PickedBar
import app.tablepro.model.grid.GridModel

/** Takes the app bar's place while rows are picked in [grid]. [actions] come after Copy. */
@Composable
fun SelectionBar(
    grid: GridModel,
    modifier: Modifier = Modifier,
    actions: List<BarAction> = emptyList(),
) {
    val selection by grid.selection.collectAsStateWithLifecycle()
    val copier = rememberCopier()
    var picksFormat by remember { mutableStateOf(false) }
    val count = selection.rows.size
    val copy = BarAction(stringResource(R.string.copy), R.drawable.ic_content_copy, count > 0) { picksFormat = true }
    val selectAll =
        BarAction(stringResource(R.string.grid_select_all), R.drawable.ic_select_all) {
            grid.select { it.selectAll(grid.uiState.value.rowCount) }
        }
    PickedBar(
        pluralStringResource(R.plurals.grid_selected, count, count),
        onClear = { grid.select { it.clear() } },
        modifier,
    ) {
        Box {
            BarActions(shown = 2, listOf(copy) + actions + selectAll)
            DropdownMenu(expanded = picksFormat, onDismissRequest = { picksFormat = false }) {
                CopyFormatItems { format ->
                    picksFormat = false
                    copier.copy { grid.copy(format) }
                }
            }
        }
    }
    CopyProblemDialog(copier)
}
