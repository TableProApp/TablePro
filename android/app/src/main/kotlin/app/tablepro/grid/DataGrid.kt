package app.tablepro.grid

import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.ScrollableDefaults
import androidx.compose.foundation.gestures.scrollable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.overscroll
import androidx.compose.foundation.rememberOverscrollEffect
import androidx.compose.material3.nonInteractiveScrollbar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.semantics.CollectionInfo
import androidx.compose.ui.semantics.ScrollAxisRange
import androidx.compose.ui.semantics.collectionInfo
import androidx.compose.ui.semantics.horizontalScrollAxisRange
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.model.grid.GridCell
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSort

/**
 * Rows and columns of one result set, for a table's page and a query's result alike. It draws what [grid] has read
 * and tells it what is on the screen, so a million rows cost what the screen shows. What it knows of the rows is in
 * [GridModel]: the grid has no idea what a table is.
 *
 * ```
 * val grid = GridModel(resultSet, columnCount = page.visibleColumns, viewModelScope, keyColumn = 0)
 * // in the view model, for each RunEvent that says so: grid.refresh()
 * DataGrid(grid, onOpenRow = { row -> open(row) }, sort = sort, onSort = viewModel::sort)
 * ```
 *
 * A finger moves the current cell with a tap, opens the row with a second one, and picks rows with a long press that
 * may go on as a drag. A mouse adds Ctrl, Shift and a menu on right-click, and a keyboard does all of it from one
 * focus stop. [GridModel.selection] says what is picked: show a [SelectionBar] while it is not empty.
 *
 * @param onOpenRow a row by its place in the result set.
 * @param onSort what a column's menu asks for: a sort, or null to take it off. Null when these rows cannot be sorted.
 * @param rowMenu more items for the right-click menu. Call `close` when one is picked.
 */
@Composable
fun DataGrid(
    grid: GridModel,
    onOpenRow: (row: Int) -> Unit,
    modifier: Modifier = Modifier,
    state: DataGridState = rememberDataGridState(),
    sort: GridSort? = null,
    onSort: ((GridSort?) -> Unit)? = null,
    contentPadding: PaddingValues = PaddingValues(),
    rowMenu: (@Composable (row: Int, close: () -> Unit) -> Unit)? = null,
) {
    val uiState = grid.uiState.collectAsStateWithLifecycle()
    // Not each time cells were read: only the rows ask about those, while they draw.
    val columns by remember(grid) { derivedStateOf { uiState.value.columns } }
    if (columns.isEmpty()) {
        Box(modifier.fillMaxSize())
        return
    }
    val direction = LocalLayoutDirection.current
    // The header and the rows move aside together, and only the rows scroll under what is above and below.
    val sides =
        PaddingValues(
            start = contentPadding.calculateStartPadding(direction),
            end = contentPadding.calculateEndPadding(direction),
        )
    val ends =
        PaddingValues(top = contentPadding.calculateTopPadding(), bottom = contentPadding.calculateBottomPadding())
    BoxWithConstraints(modifier.fillMaxSize().padding(sides)) {
        val width = constraints.maxWidth
        val measurer = rememberTextMeasurer(CACHED_TEXTS)
        val style = rememberGridStyle(state.textScale, measurer)
        val hasKey = grid.keyColumn != null
        val layout = remember(columns, hasKey, style, width) { GridLayout.of(columns, hasKey, style, measurer, width) }
        SideEffect { state.fit(layout) }
        val interactions = remember { MutableInteractionSource() }
        val selection = grid.selection.collectAsStateWithLifecycle()
        val hasFocus = interactions.collectIsFocusedAsState()
        val resources = LocalResources.current
        val scene =
            remember(grid, state, layout, style, resources, direction) {
                GridScene(grid, state, layout, style, measurer, resources, direction, uiState, selection, hasFocus)
            }
        GridBody(scene, interactions, onOpenRow, sort, onSort, ends, rowMenu)
    }
}

@Composable
private fun GridBody(
    scene: GridScene,
    interactions: MutableInteractionSource,
    onOpenRow: (Int) -> Unit,
    sort: GridSort?,
    onSort: ((GridSort?) -> Unit)?,
    contentPadding: PaddingValues,
    rowMenu: (@Composable (row: Int, close: () -> Unit) -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val state = scene.state
    val currentOnOpenRow by rememberUpdatedState(onOpenRow)
    val copier = rememberCopier()
    val focus = remember { FocusRequester() }
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val inputMode = LocalInputModeManager.current
    var menu by remember(scene.grid) { mutableStateOf<CellMenu?>(null) }
    val input =
        remember(scene, scope, haptics, copier) {
            GridInput(
                scene = scene,
                scope = scope,
                haptics = haptics,
                onOpenRow = { currentOnOpenRow(it) },
                onMenu = { cell, at -> menu = CellMenu(cell, at ?: scene.cornerOf(cell)) },
                onCopy = { copier.copy { scene.grid.copy() } },
                takeFocus = { focus.requestFocus() },
            )
        }
    val overscroll = rememberOverscrollEffect()
    val rowCount by remember(scene) { derivedStateOf { scene.uiState.rowCount } }
    val hasReader by rememberHasReader()
    val edge = with(LocalDensity.current) { EDGE.toPx() }

    LaunchedEffect(scene) {
        snapshotFlow { state.rowsShown() to scene.columnsShown() }
            .collect { (rows, columns) -> scene.grid.show(rows, columns) }
    }
    LaunchedEffect(input, edge) { input.followDrag(edge) }

    Column(
        modifier
            .fillMaxSize()
            .overscroll(overscroll)
            .scrollable(
                state = state.horizontal,
                orientation = Orientation.Horizontal,
                overscrollEffect = overscroll,
                reverseDirection =
                    ScrollableDefaults
                        .reverseDirection(scene.layoutDirection, Orientation.Horizontal, reverseScrolling = false),
            ).semantics { horizontalScrollAxisRange = ScrollAxisRange({ state.offset }, { state.maxOffset }) }
            .gridZoom(input),
    ) {
        GridHeader(scene, sort, onSort, onCopyName = { copier.copyText(it.name) }, Modifier.fillMaxWidth())
        Box(Modifier.weight(1f)) {
            LazyColumn(
                state = state.list,
                contentPadding = contentPadding,
                modifier =
                    Modifier
                        .fillMaxSize()
                        .nonInteractiveScrollbar(state.horizontalIndicator, Orientation.Horizontal)
                        .rowScrollbar(state.list)
                        .semantics { collectionInfo = CollectionInfo(rowCount, scene.layout.columns.size) }
                        .focusRequester(focus)
                        .onFocusChanged {
                            if (it.isFocused && inputMode.inputMode == InputMode.Keyboard) input.onKeyboardFocus()
                        }.onKeyEvent(input::onKey)
                        .focusable(interactionSource = interactions)
                        .gridCells(input),
            ) {
                items(rowCount, contentType = { "row" }) { row ->
                    GridRow(row, scene, hasReader, onOpen = { currentOnOpenRow(row) }, Modifier.fillMaxWidth())
                }
            }
            GridCellMenu(menu, scene, copier, onOpenRow, onClose = { menu = null }, rowMenu)
        }
    }
    CopyProblemDialog(copier)
}

private fun DataGridState.rowsShown(): IntRange {
    val shown = list.layoutInfo.visibleItemsInfo
    return if (shown.isEmpty()) IntRange.EMPTY else shown.first().index..shown.last().index
}

/** By their place in the result set, without the key column, which the model reads anyway. */
private fun GridScene.columnsShown(): IntRange {
    val columns = layout.visible(state.offset).map { layout.columns[it].index }
    return if (columns.isEmpty()) 0..0 else columns.min()..columns.max()
}

/** Under the cell, for a menu a key opens. */
private fun GridScene.cornerOf(cell: GridCell): Offset {
    val place = layout.placeOf(cell.column) ?: 0
    val start = if (layout.hasKey && place == 0) 0f else layout.keyWidth + layout.start(place) - state.offset
    val x = if (isRtl) layout.keyWidth + layout.viewport - start else start
    val row =
        state.list.layoutInfo.visibleItemsInfo
            .find { it.index == cell.row }
    return Offset(x, row?.let { (it.offset + it.size).toFloat() } ?: 0f)
}

private const val CACHED_TEXTS = 1024
private val EDGE = 48.dp
