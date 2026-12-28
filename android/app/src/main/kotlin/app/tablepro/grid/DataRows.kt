package app.tablepro.grid

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.window.core.layout.WindowSizeClass
import app.tablepro.R
import app.tablepro.common.BarAction
import app.tablepro.common.isTallWindow
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSort
import app.tablepro.model.grid.RowLayout

/** What the person chose, or cards in a narrow window and a grid from a medium one up, and in one too low for cards. */
@Composable
fun rowLayout(chosen: RowLayout?): RowLayout {
    if (chosen != null) return chosen
    val window = currentWindowAdaptiveInfoV2().windowSizeClass
    val isWide = window.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND)
    return if (isWide || !isTallWindow()) RowLayout.Grid else RowLayout.Cards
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
internal fun layoutAction(
    layout: RowLayout,
    onChoose: (RowLayout) -> Unit,
): BarAction =
    when (layout) {
        RowLayout.Cards -> {
            BarAction(stringResource(R.string.grid_show_grid), R.drawable.ic_grid_on) { onChoose(RowLayout.Grid) }
        }

        RowLayout.Grid -> {
            BarAction(stringResource(R.string.grid_show_cards), R.drawable.ic_view_agenda) { onChoose(RowLayout.Cards) }
        }
    }

/** Begins to pick rows without a long press, which not everybody finds or can do. */
@Composable
internal fun selectAction(grid: GridModel): BarAction =
    BarAction(stringResource(R.string.grid_select_rows), R.drawable.ic_check_box) { grid.select { it.start() } }
