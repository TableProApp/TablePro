package app.tablepro.browse

import androidx.annotation.DrawableRes
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSort

/** Sorting where there is no column header to do it from. The sorted column turns around when it is picked again. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SortSheet(
    grid: GridModel,
    sort: GridSort?,
    onSort: (GridSort?) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val uiState by grid.uiState.collectAsStateWithLifecycle()
    ModalBottomSheet(onDismissRequest = onClose, modifier = modifier) {
        Text(
            stringResource(R.string.table_sort),
            Modifier.padding(horizontal = 24.dp).semantics { heading() },
            style = MaterialTheme.typography.titleLarge,
        )
        LazyColumn(Modifier.padding(top = 8.dp)) {
            item(contentType = "none") {
                SortItem(
                    stringResource(R.string.table_sort_none),
                    isSorted = sort == null,
                    icon = R.drawable.ic_check,
                    state = null,
                ) { onSort(null) }
            }
            items(uiState.columns, contentType = { "column" }) { column ->
                val ascending = sort?.takeIf { it.column == column.index }?.ascending
                val state = if (ascending == false) R.string.grid_sorted_descending else R.string.grid_sorted_ascending
                SortItem(
                    column.name,
                    isSorted = ascending != null,
                    icon = if (ascending == false) R.drawable.ic_arrow_downward else R.drawable.ic_arrow_upward,
                    state = stringResource(state),
                ) { onSort(GridSort(column.index, ascending = ascending != true)) }
            }
        }
    }
}

@Composable
private fun SortItem(
    label: String,
    isSorted: Boolean,
    @DrawableRes icon: Int,
    state: String?,
    onClick: () -> Unit,
) = ListItem(
    selected = isSorted,
    onClick = onClick,
    modifier = Modifier.padding(horizontal = 8.dp),
    trailingContent = { if (isSorted) Icon(painterResource(icon), state) },
    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
) { Text(label) }
