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
    var isMenuOpen by remember { mutableStateOf(false) }
    val count = selection.rows.size
    TopAppBar(
        modifier = modifier,
        title = { Text(pluralStringResource(R.plurals.grid_selected, count, count)) },
        navigationIcon = {
            IconButton(onClick = { grid.select { it.clear() } }) {
                Icon(painterResource(R.drawable.ic_close), stringResource(R.string.grid_clear_selection))
            }
        },
        actions = {
            Box {
                IconButton(onClick = { picksFormat = true }) {
                    Icon(painterResource(R.drawable.ic_content_copy), stringResource(R.string.grid_copy))
                }
                DropdownMenu(expanded = picksFormat, onDismissRequest = { picksFormat = false }) {
                    CopyFormatItems { format ->
                        picksFormat = false
                        copier.copy { grid.copy(format) }
                    }
                }
            }
            actions()
            Box {
                IconButton(onClick = { isMenuOpen = true }) {
                    Icon(painterResource(R.drawable.ic_more_vert), stringResource(R.string.grid_more))
                }
                DropdownMenu(expanded = isMenuOpen, onDismissRequest = { isMenuOpen = false }) {
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.grid_select_all)) },
                        onClick = {
                            isMenuOpen = false
                            grid.select { it.selectAll(grid.uiState.value.rowCount) }
                        },
                    )
                }
            }
        },
        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
    )
    CopyProblemDialog(copier)
}
