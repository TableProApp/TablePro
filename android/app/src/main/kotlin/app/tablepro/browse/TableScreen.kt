package app.tablepro.browse

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarAction
import app.tablepro.common.BarActions
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.common.ProgressLine
import app.tablepro.common.barScrolling
import app.tablepro.common.isLargeText
import app.tablepro.common.isWindowOnItsSide
import app.tablepro.common.withoutTop
import app.tablepro.grid.DataRows
import app.tablepro.grid.SelectionBar
import app.tablepro.grid.StartAtTop
import app.tablepro.grid.layoutAction
import app.tablepro.grid.rememberDataGridState
import app.tablepro.grid.rowLayout
import app.tablepro.grid.selectAction
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.ShownPage
import app.tablepro.model.browse.StructureState
import app.tablepro.model.browse.TableUiState
import app.tablepro.model.browse.TableViewModel
import app.tablepro.model.grid.GridSelection
import app.tablepro.model.grid.GridSort
import app.tablepro.model.grid.RowLayout
import app.tablepro.model.grid.RowLayoutViewModel

/** [onBack] is null beside the list it was opened from. [isLook] is for a page that changes nothing. */
@Composable
fun TableScreen(
    name: String,
    place: Place,
    onBack: (() -> Unit)?,
    onOpenRow: (sourceId: String?, view: PageView, place: Int?) -> Unit,
    viewModel: TableViewModel,
    layouts: RowLayoutViewModel,
    isLook: Boolean = false,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val structure by viewModel.structure.collectAsStateWithLifecycle()
    val layout by layouts.chosen.collectAsStateWithLifecycle()
    TableScreen(
        name = name,
        place = place,
        uiState = uiState,
        structure = structure,
        layout = rowLayout(layout),
        actions =
            TableActions(
                onBack = onBack,
                onOpenRow = { page, row -> onOpenRow(page.sourceId, page.view, row) },
                onAddRow = { onOpenRow(null, PageView(), null) }.takeUnless { isLook },
                onRefresh = viewModel::refresh,
                onRetry = viewModel::retry,
                onDismissError = viewModel::dismissError,
                onSort = viewModel::sort,
                onDescribe = viewModel::describe,
                onChooseLayout = layouts::choose,
                onDelete = viewModel::askToDelete,
                pages =
                    PageActions(
                        onPrevious = viewModel::previous,
                        onNext = viewModel::next,
                        onGoTo = viewModel::goToPage,
                        onResize = viewModel::resize,
                        onCount = viewModel::count,
                    ),
                delete =
                    SaveActions(
                        onConfirm = viewModel::confirmDelete,
                        onStop = viewModel::stopDelete,
                        onDismiss = viewModel::dismissDelete,
                    ),
            ),
    )
}

/** What a person can do with a table. */
class TableActions(
    val onBack: (() -> Unit)? = null,
    val onOpenRow: (ShownPage, row: Int) -> Unit = { _, _ -> },
    /** Null where the table is only looked at. Its rows can't be deleted there either. */
    val onAddRow: (() -> Unit)? = {},
    val onRefresh: () -> Unit = {},
    val onRetry: () -> Unit = {},
    val onDismissError: () -> Unit = {},
    val onSort: (GridSort?) -> Unit = {},
    val onDescribe: () -> Unit = {},
    val onChooseLayout: (RowLayout) -> Unit = {},
    val onDelete: () -> Unit = {},
    val pages: PageActions = PageActions(),
    val delete: SaveActions = SaveActions({}, {}, {}),
)

private enum class TableTab(
    val label: Int,
) {
    Rows(R.string.table_rows),
    Structure(R.string.table_structure),
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TableScreen(
    name: String,
    place: Place,
    uiState: TableUiState,
    structure: StructureState,
    layout: RowLayout,
    actions: TableActions,
    modifier: Modifier = Modifier,
) {
    var tab by rememberSaveable { mutableStateOf(TableTab.Rows) }
    var arePageOptionsOpen by rememberSaveable { mutableStateOf(false) }
    val page = uiState.page
    val selection =
        page
            ?.grid
            ?.selection
            ?.collectAsStateWithLifecycle()
            ?.value ?: GridSelection()
    val rowsShown =
        page
            ?.grid
            ?.uiState
            ?.collectAsStateWithLifecycle()
            ?.value
            ?.rowCount ?: 0
    val onAdd = actions.onAddRow.takeIf { page != null && page.lock == null }

    val isSelecting = selection.isSelecting && tab == TableTab.Rows
    BackHandler(enabled = isSelecting) { page?.grid?.select { it.clear() } }
    val currentActions by rememberUpdatedState(actions)
    if (tab == TableTab.Structure) LaunchedEffect(Unit) { currentActions.onDescribe() }

    // An empty table has no pages, and its message has the button that adds a row.
    val pages =
        page?.takeIf { tab == TableTab.Rows && (rowsShown > 0 || it.view.offset > 0) }?.let {
            PagesUiState(it.view, rowsShown, uiState.hasNext, uiState.rowCount, it.canSeek)
        }
    // Where every line counts, the bars leave with what is scrolled and the pages are in the one at the top.
    val isLow = isWindowOnItsSide()
    val scrolling = barScrolling()
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            Column {
                if (isSelecting && page != null) {
                    SelectionBar(page.grid, actions = listOfNotNull(deleteAction(selection, actions, onAdd != null)))
                } else {
                    PageBar(name, place = place, onBack = actions.onBack, scrolling = scrolling) {
                        if (isLow && pages != null) {
                            PageButtons(pages, actions.pages, arePageOptionsOpen, { arePageOptionsOpen = it })
                        }
                        TableActionButtons(tab, uiState, layout, actions, onAdd.takeIf { isLow && pages != null })
                    }
                }
                PrimaryTabRow(selectedTabIndex = tab.ordinal) {
                    TableTab.entries.forEach {
                        Tab(
                            selected = it == tab,
                            onClick = { tab = it },
                            text = { Text(stringResource(it.label)) },
                            unselectedContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        },
        bottomBar = {
            if (!isLow && pages != null) {
                PagesBar(pages, actions.pages, arePageOptionsOpen, { arePageOptionsOpen = it }, onAdd)
            }
        },
    ) { insets ->
        // Each tab keeps its place while the other one is on the screen.
        val tabs = rememberSaveableStateHolder()
        Box(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets)) {
            tabs.SaveableStateProvider(tab) {
                when (tab) {
                    TableTab.Rows -> Rows(name, uiState, page, rowsShown, layout, onAdd, actions, insets.withoutTop())
                    TableTab.Structure -> StructurePage(structure, actions.onRetry, insets.withoutTop())
                }
            }
        }
    }

    DeleteDialog(uiState.delete, name, actions.delete)
}

@Composable
private fun deleteAction(
    selection: GridSelection,
    actions: TableActions,
    canChange: Boolean,
): BarAction? =
    BarAction(
        stringResource(R.string.delete),
        R.drawable.ic_delete,
        enabled = selection.rows.isNotEmpty(),
        onClick = actions.onDelete,
    ).takeIf { canChange }

@Composable
private fun TableActionButtons(
    tab: TableTab,
    uiState: TableUiState,
    layout: RowLayout,
    actions: TableActions,
    onAdd: (() -> Unit)?,
) {
    var picksSort by rememberSaveable { mutableStateOf(false) }
    val refresh =
        BarAction(stringResource(R.string.objects_refresh), R.drawable.ic_refresh, onClick = actions.onRefresh)
    val grid = uiState.page?.grid
    if (tab == TableTab.Structure || grid == null) return BarActions(shown = 1, listOf(refresh))
    val sort = BarAction(stringResource(R.string.table_sort), R.drawable.ic_sort) { picksSort = true }
    val add = onAdd?.let { BarAction(stringResource(R.string.table_add_row), R.drawable.ic_add, onClick = it) }
    Box {
        BarActions(
            // The pages are in this bar too then, and the name of the table has to fit.
            shown = if (isWindowOnItsSide() && isLargeText()) 0 else 1,
            listOfNotNull(add, layoutAction(layout, actions.onChooseLayout), selectAction(grid), sort, refresh),
        )
        if (picksSort) SortSheet(grid, uiState.view.sort, actions.onSort, onClose = { picksSort = false })
    }
}

@Composable
private fun Rows(
    name: String,
    uiState: TableUiState,
    page: ShownPage?,
    rowsShown: Int,
    layout: RowLayout,
    onAdd: (() -> Unit)?,
    actions: TableActions,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    val error = uiState.error
    if (page == null) {
        if (error == null) {
            LoadingPlaceholder(stringResource(R.string.table_reading), modifier.padding(insets))
        } else {
            ErrorPlaceholder(
                stringResource(R.string.table_failed),
                error,
                actions.onRetry,
                modifier.padding(insets),
            )
        }
        return
    }
    Column(modifier) {
        if (uiState.isReading) ProgressLine(stringResource(R.string.table_reading))
        if (error != null) {
            ErrorNotice(
                stringResource(R.string.table_failed),
                error,
                actionLabel = stringResource(R.string.retry),
                onAction = actions.onRetry,
                onClose = actions.onDismissError,
            )
        }
        uiState.cutAt?.let { rows ->
            Surface(color = MaterialTheme.colorScheme.secondaryContainer) {
                Text(
                    pluralStringResource(R.plurals.table_cut, rows.toInt(), rows.toInt()),
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
        when {
            rowsShown > 0 -> {
                val state = rememberDataGridState()
                StartAtTop(state, rows = page.view.toString())
                DataRows(
                    grid = page.grid,
                    layout = layout,
                    onOpenRow = { actions.onOpenRow(page, it) },
                    state = state,
                    sort = uiState.view.sort,
                    onSort = actions.onSort,
                    contentPadding = insets,
                )
            }

            page.view.offset > 0 -> {
                Placeholder(
                    icon = R.drawable.ic_table,
                    title = stringResource(R.string.table_past_end),
                    modifier = Modifier.padding(insets),
                    actionLabel = stringResource(R.string.table_first_page),
                    onAction = { actions.pages.onGoTo(1) },
                )
            }

            !uiState.isReading -> {
                Placeholder(
                    icon = R.drawable.ic_table,
                    title = stringResource(R.string.table_empty, name),
                    modifier = Modifier.padding(insets),
                    actionLabel = onAdd?.let { stringResource(R.string.table_add_row) },
                    onAction = onAdd ?: {},
                )
            }
        }
    }
}
