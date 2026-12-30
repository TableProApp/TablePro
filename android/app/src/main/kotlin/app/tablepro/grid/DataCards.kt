package app.tablepro.grid

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.model.grid.CellContent
import app.tablepro.model.grid.GridColumn
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridRow

/**
 * The same rows as [DataGrid], one card each with the key and the first fields: for a narrow window, and for whoever
 * finds a card easier to read or to hear. A tap opens a row, and a long press starts picking rows.
 */
@Composable
fun DataCards(
    grid: GridModel,
    onOpenRow: (row: Int) -> Unit,
    modifier: Modifier = Modifier,
    list: LazyListState = rememberLazyListState(),
    contentPadding: PaddingValues = PaddingValues(),
) {
    val uiState by grid.uiState.collectAsStateWithLifecycle()
    val selection by grid.selection.collectAsStateWithLifecycle()
    // At a large text size, fewer fields leave room for a second card.
    val fields = if (LocalDensity.current.fontScale > LARGE_TEXT) LARGE_TEXT_FIELDS else FIELDS
    val columns = uiState.columns.take(fields)

    LaunchedEffect(grid, list, fields) {
        val last =
            grid.uiState.value.columns
                .take(fields)
                .maxOfOrNull { it.index } ?: (fields - 1)
        snapshotFlow { list.layoutInfo.visibleItemsInfo }.collect { shown ->
            if (shown.isNotEmpty()) grid.show(shown.first().index..shown.last().index, 0..last)
        }
    }

    LazyColumn(
        state = list,
        modifier =
            modifier
                .fillMaxSize()
                .rowScrollbar(list),
        contentPadding = contentPadding.with(16.dp),
        verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap),
    ) {
        items(uiState.rowCount, contentType = { "card" }) { row ->
            val cells by remember(grid, row) { derivedStateOf { uiState.cells.row(row) } }
            RowCard(
                cells = cells,
                columns = columns,
                hiddenColumns = uiState.columns.size - columns.size,
                place = row,
                rowCount = uiState.rowCount,
                isPicked = if (selection.isSelecting) row in selection.rows else null,
                onOpen = { onOpenRow(row) },
                onPick = { grid.select { it.toggle(row) } },
            )
        }
    }
}

@Composable
private fun RowCard(
    cells: GridRow,
    columns: List<GridColumn>,
    hiddenColumns: Int,
    place: Int,
    rowCount: Int,
    isPicked: Boolean?,
    onOpen: () -> Unit,
    onPick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val title = columns.firstOrNull()
    val overline: @Composable () -> Unit = {
        Text(title?.name.orEmpty(), maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
    val fields: @Composable () -> Unit = { Fields(cells, columns.drop(1), hiddenColumns) }
    val headline: @Composable () -> Unit = {
        CellText(null, title?.let { cells.cell(it.index) })
    }
    val shapes = ListItemDefaults.segmentedShapes(place, rowCount)
    val colors = ListItemDefaults.segmentedColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)
    val pickLabel = stringResource(R.string.grid_select_row)
    if (isPicked == null) {
        SegmentedListItem(
            onClick = onOpen,
            shapes = shapes,
            modifier = modifier,
            colors = colors,
            overlineContent = overline,
            supportingContent = fields,
            onLongClick = onPick,
            onLongClickLabel = pickLabel,
            content = headline,
        )
    } else {
        SegmentedListItem(
            checked = isPicked,
            onCheckedChange = { onPick() },
            shapes = shapes,
            modifier = modifier,
            colors = colors,
            leadingContent = {
                Icon(
                    painterResource(if (isPicked) R.drawable.ic_check_box else R.drawable.ic_check_box_outline_blank),
                    contentDescription = null,
                )
            },
            overlineContent = overline,
            supportingContent = fields,
            content = headline,
        )
    }
}

@Composable
private fun Fields(
    cells: GridRow,
    columns: List<GridColumn>,
    hiddenColumns: Int,
    modifier: Modifier = Modifier,
) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        columns.forEach { column -> CellText(column.name, cells.cell(column.index)) }
        if (hiddenColumns > 0) {
            Text(
                pluralStringResource(R.plurals.grid_more_columns, hiddenColumns, hiddenColumns),
                style = MaterialTheme.typography.labelSmall,
            )
        }
    }
}

/** A field's name is gray, so its value is not, unless it is missing. */
@Composable
private fun CellText(
    name: String?,
    content: CellContent?,
    modifier: Modifier = Modifier,
) {
    val value =
        when (content) {
            null -> ""
            CellContent.Null -> stringResource(R.string.grid_null)
            CellContent.Unreadable -> stringResource(R.string.grid_unreadable)
            is CellContent.Text -> if (content.isCut) content.text + "…" else content.text
        }
    val color = MaterialTheme.colorScheme.onSurface
    Text(
        buildAnnotatedString {
            if (name != null) append("$name  ")
            when (content) {
                is CellContent.Text -> withStyle(SpanStyle(color, fontFamily = FontFamily.Monospace)) { append(value) }
                else -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(value) }
            }
        },
        modifier,
        // The value is not mirrored with the app: a date would change its parts around.
        style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun PaddingValues.with(sides: Dp): PaddingValues {
    val direction = LocalLayoutDirection.current
    return PaddingValues(
        start = calculateStartPadding(direction) + sides,
        top = calculateTopPadding() + 8.dp,
        end = calculateEndPadding(direction) + sides,
        bottom = calculateBottomPadding() + sides,
    )
}

private const val FIELDS = 5
private const val LARGE_TEXT_FIELDS = 3
private const val LARGE_TEXT = 1.5f
