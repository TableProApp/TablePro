package app.tablepro.grid

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.RowScope
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.PickedBar
import app.tablepro.model.grid.GridModel

/** Takes the app bar's place while rows are picked in [grid]. [actions] come after Copy, before the overflow menu. */
@Composable
fun SelectionBar(
    grid: GridModel,
    modifier: Modifier = Modifier,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val selection by grid.selection.collectAsStateWithLifecycle()
    val copier = rememberCopier()
    var picksFormat by remember { mutableStateOf(false) }
    val count = selection.rows.size
    PickedBar(
        pluralStringResource(R.plurals.grid_selected, count, count),
        onClear = { grid.select { it.clear() } },
        modifier,
    ) {
        Box {
            BarButton(R.drawable.ic_content_copy, stringResource(R.string.copy), onClick = { picksFormat = true })
            DropdownMenu(expanded = picksFormat, onDismissRequest = { picksFormat = false }) {
                CopyFormatItems { format ->
                    picksFormat = false
                    copier.copy { grid.copy(format) }
                }
            }
        }
        actions()
        MoreMenu { close ->
            MenuAction(stringResource(R.string.grid_select_all), close) {
                grid.select { it.selectAll(grid.uiState.value.rowCount) }
            }
        }
    }
    CopyProblemDialog(copier)
}
