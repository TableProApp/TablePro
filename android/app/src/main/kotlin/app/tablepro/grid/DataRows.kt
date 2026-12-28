package app.tablepro.grid

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.window.core.layout.WindowSizeClass
import app.tablepro.R
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSort
import app.tablepro.model.grid.RowLayout

/** What the person chose, or cards in a narrow window and a grid from a medium one up. */
@Composable
fun rowLayout(chosen: RowLayout?): RowLayout {
    if (chosen != null) return chosen
    val window = currentWindowAdaptiveInfoV2().windowSizeClass
    val isWide = window.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND)
    return if (isWide) RowLayout.Grid else RowLayout.Cards
}

/** Rows in [layout], see [DataGrid] and [DataCards]. A switch keeps the place and what is picked. */
@Composable
fun DataRows(
    grid: GridModel,
    layout: RowLayout,
    onOpenRow: (row: Int) -> Unit,
    modifier: Modifier = Modifier,
    state: DataGridState = rememberDataGridState(),
    sort: GridSort? = null,
    onSort: ((GridSort?) -> Unit)? = null,
    contentPadding: PaddingValues = PaddingValues(),
    rowMenu: (@Composable (row: Int, close: () -> Unit) -> Unit)? = null,
) = when (layout) {
    RowLayout.Cards -> DataCards(grid, onOpenRow, modifier, state.list, contentPadding)
    RowLayout.Grid -> DataGrid(grid, onOpenRow, modifier, state, sort, onSort, contentPadding, rowMenu)
}

/** Switches to the layout that is not on. */
@Composable
fun RowLayoutButton(
    layout: RowLayout,
    onChoose: (RowLayout) -> Unit,
    modifier: Modifier = Modifier,
) {
    val other = if (layout == RowLayout.Cards) RowLayout.Grid else RowLayout.Cards
    IconButton(onClick = { onChoose(other) }, modifier) {
        when (other) {
            RowLayout.Cards -> {
                Icon(
                    painterResource(R.drawable.ic_view_agenda),
                    stringResource(R.string.grid_show_cards),
                )
            }

            RowLayout.Grid -> {
                Icon(painterResource(R.drawable.ic_grid_on), stringResource(R.string.grid_show_grid))
            }
        }
    }
}
