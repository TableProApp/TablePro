package app.tablepro.grid

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.model.grid.GridColumn
import app.tablepro.model.grid.GridSort
import kotlin.math.roundToInt

/** The columns' names, scrolled sideways with the rows. Only the ones on the screen exist. */
@Composable
internal fun GridHeader(
    scene: GridScene,
    sort: GridSort?,
    onSort: ((GridSort?) -> Unit)?,
    onCopyName: (GridColumn) -> Unit,
    modifier: Modifier = Modifier,
) {
    val layout = scene.layout
    val state = scene.state
    val shown by remember(scene) { derivedStateOf { layout.visible(state.offset) } }
    val places = (if (layout.hasKey) listOf(0) else emptyList()) + shown
    val hairline = scene.style.hairline.toFloat()
    val lineColor = scene.style.line
    Layout(
        modifier =
            modifier
                .background(MaterialTheme.colorScheme.surfaceContainer)
                .clipToBounds()
                .drawWithContent {
                    drawContent()
                    drawRect(lineColor, Offset(0f, size.height - hairline), Size(size.width, hairline))
                },
        content = {
            places.forEach { place ->
                key(place) {
                    val column = layout.columns[place]
                    HeaderCell(
                        column = column,
                        style = scene.style,
                        ascending = sort?.takeIf { it.column == column.index }?.ascending,
                        onSort = onSort,
                        onCopyName = { onCopyName(column) },
                        modifier = Modifier.background(MaterialTheme.colorScheme.surfaceContainer),
                    )
                }
            }
        },
    ) { cells, constraints ->
        val height = cells.indices.maxOfOrNull { cells[it].minIntrinsicHeight(layout.width(places[it])) } ?: 0
        val placed =
            cells.mapIndexed { index, cell -> cell.measure(Constraints.fixed(layout.width(places[index]), height)) }
        layout(constraints.maxWidth, height) {
            placed.forEachIndexed { index, cell ->
                val place = places[index]
                val isKey = layout.hasKey && place == 0
                val x = if (isKey) 0 else layout.keyWidth + layout.start(place) - state.offset.roundToInt()
                cell.placeRelative(x, 0, zIndex = if (isKey) 1f else 0f)
            }
        }
    }
}

@Composable
private fun HeaderCell(
    column: GridColumn,
    style: GridStyle,
    ascending: Boolean?,
    onSort: ((GridSort?) -> Unit)?,
    onCopyName: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var isOpen by remember { mutableStateOf(false) }
    val sortState =
        when (ascending) {
            null -> null
            true -> stringResource(R.string.grid_sorted_ascending)
            false -> stringResource(R.string.grid_sorted_descending)
        }
    val sorts = onSort?.let { sortChoices(column, ascending, it) }.orEmpty()
    val padding = with(LocalDensity.current) { style.padding.toDp() }
    Box(
        modifier
            .fillMaxHeight()
            .clickable(role = Role.DropdownList, onClickLabel = stringResource(R.string.grid_column_options)) {
                isOpen = true
            }.semantics {
                heading()
                sortState?.let { stateDescription = it }
                customActions = sorts.map { (label, act) -> CustomAccessibilityAction(label) { act().let { true } } }
            },
    ) {
        Column(
            Modifier.heightIn(min = 48.dp).padding(horizontal = padding, vertical = 6.dp).align(Alignment.CenterStart),
            horizontalAlignment = Alignment.Start,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    column.name,
                    Modifier.weight(1f, fill = false),
                    style = style.header,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (ascending != null) {
                    Icon(
                        painterResource(if (ascending) R.drawable.ic_arrow_upward else R.drawable.ic_arrow_downward),
                        contentDescription = null,
                        modifier = Modifier.padding(start = 2.dp).size(16.dp),
                        tint = MaterialTheme.colorScheme.primary,
                    )
                }
            }
            if (column.typeName.isNotEmpty()) {
                Text(column.typeName, style = style.headerType, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        DropdownMenu(expanded = isOpen, onDismissRequest = { isOpen = false }) {
            sorts.forEach { (label, act) ->
                DropdownMenuItem(
                    text = { Text(label) },
                    onClick = {
                        isOpen = false
                        act()
                    },
                )
            }
            DropdownMenuItem(
                text = { Text(stringResource(R.string.grid_copy_name)) },
                onClick = {
                    isOpen = false
                    onCopyName()
                },
            )
        }
    }
}

/** What can still be asked for, in words. */
@Composable
private fun sortChoices(
    column: GridColumn,
    ascending: Boolean?,
    onSort: (GridSort?) -> Unit,
): List<Pair<String, () -> Unit>> =
    buildList {
        if (ascending != true) {
            add(stringResource(R.string.grid_sort_ascending) to { onSort(GridSort(column.index, ascending = true)) })
        }
        if (ascending != false) {
            add(stringResource(R.string.grid_sort_descending) to { onSort(GridSort(column.index, ascending = false)) })
        }
        if (ascending != null) add(stringResource(R.string.grid_sort_none) to { onSort(null) })
    }
