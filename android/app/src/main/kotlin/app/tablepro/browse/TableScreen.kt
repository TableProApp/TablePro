package app.tablepro.browse

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.common.rememberIsLate
import app.tablepro.common.withoutTop
import app.tablepro.grid.DataRows
import app.tablepro.grid.RowLayoutButton
import app.tablepro.grid.SelectionBar
import app.tablepro.grid.rowLayout
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.ShownPage
import app.tablepro.model.browse.StructureState
import app.tablepro.model.browse.TableUiState
import app.tablepro.model.browse.TableViewModel
import app.tablepro.model.grid.GridSelection
import app.tablepro.model.grid.GridSort
import app.tablepro.model.grid.RowLayout
import app.tablepro.model.grid.RowLayoutViewModel

/** [onBack] is null beside the list it was opened from. */
@Composable
fun TableScreen(
    name: String,
    place: Place,
    onBack: (() -> Unit)?,
    onOpenRow: (sourceId: String?, view: PageView, place: Int?) -> Unit,
    viewModel: TableViewModel,
    layouts: RowLayoutViewModel,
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
                onAddRow = { onOpenRow(null, PageView(), null) },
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
    val onAddRow: () -> Unit = {},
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
    var picksPage by rememberSaveable { mutableStateOf(false) }
    var picksSort by rememberSaveable { mutableStateOf(false) }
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
    val canChange = page != null && page.lock == null

    val isSelecting = selection.isSelecting && tab == TableTab.Rows
    BackHandler(enabled = isSelecting) { page?.grid?.select { it.clear() } }
    val currentActions by rememberUpdatedState(actions)
    if (tab == TableTab.Structure) LaunchedEffect(Unit) { currentActions.onDescribe() }

    Scaffold(
        modifier = modifier,
        topBar = {
            Column {
                if (isSelecting && page != null) {
                    SelectionBar(page.grid) {
                        if (canChange) {
                            BarButton(R.drawable.ic_delete, stringResource(R.string.delete), actions.onDelete)
                        }
                    }
                } else {
                    PageBar(name, place = place, onBack = actions.onBack) {
                        if (tab == TableTab.Rows) RowLayoutButton(layout, actions.onChooseLayout)
                        Box {
                            MoreMenu { close ->
                                MenuAction(stringResource(R.string.objects_refresh), close, onClick = actions.onRefresh)
                                if (tab == TableTab.Rows) {
                                    MenuAction(stringResource(R.string.table_sort), close) { picksSort = true }
                                }
                            }
                            if (picksSort && page != null) {
                                SortSheet(
                                    page.grid,
                                    uiState.view.sort,
                                    actions.onSort,
                                    onClose = { picksSort = false },
                                )
                            }
                        }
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
            // An empty table has no pages, and its message has the button that adds a row.
            if (tab == TableTab.Rows && page != null && (rowsShown > 0 || page.view.offset > 0)) {
                PagesBar(
                    view = page.view,
                    rowsShown = rowsShown,
                    hasNext = uiState.hasNext,
                    rowCount = uiState.rowCount,
                    actions = actions.pages,
                    onOptions = { picksPage = true },
                    onAdd = actions.onAddRow.takeIf { canChange },
                ) {
                    if (picksPage) {
                        PagesSheet(
                            page.view,
                            page.canSeek,
                            uiState.rowCount,
                            actions.pages,
                            onClose = { picksPage = false },
                        )
                    }
                }
            }
        },
    ) { insets ->
        Box(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets)) {
            when (tab) {
                TableTab.Rows -> Rows(name, uiState, page, rowsShown, layout, canChange, actions, insets.withoutTop())
                TableTab.Structure -> StructurePage(structure, actions.onRetry, insets.withoutTop())
            }
        }
    }

    DeleteDialog(uiState.delete, name, actions.delete)
}

@Composable
private fun Rows(
    name: String,
    uiState: TableUiState,
    page: ShownPage?,
    rowsShown: Int,
    layout: RowLayout,
    canChange: Boolean,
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
        if (uiState.isReading) ReadingLine()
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
                DataRows(
                    grid = page.grid,
                    layout = layout,
                    onOpenRow = { actions.onOpenRow(page, it) },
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
                    actionLabel = if (canChange) stringResource(R.string.table_add_row) else null,
                    onAction = actions.onAddRow,
                )
            }
        }
    }
}

/** Over the page before, which stays until the next one is here. */
@Composable
private fun ReadingLine() {
    if (!rememberIsLate()) return
    val label = stringResource(R.string.table_reading)
    LinearProgressIndicator(Modifier.fillMaxWidth().semantics { contentDescription = label })
}
