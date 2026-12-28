package app.tablepro.query

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.Notice
import app.tablepro.common.NoticeAction
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.common.withoutTop
import app.tablepro.grid.CopyProblemDialog
import app.tablepro.grid.DataRows
import app.tablepro.grid.RowLayoutButton
import app.tablepro.grid.SelectionBar
import app.tablepro.grid.rememberCopier
import app.tablepro.grid.rowLayout
import app.tablepro.model.grid.GridSelection
import app.tablepro.model.grid.RowLayout
import app.tablepro.model.grid.RowLayoutViewModel
import app.tablepro.model.query.QueryEntry
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.QueryRows
import app.tablepro.model.query.ResultsViewModel
import app.tablepro.model.query.TransactionUiState
import app.tablepro.model.query.TransactionViewModel

/**
 * What the last run gave: a tab for each set of rows, and one for all that was said. [isAlone] is false beside the
 * editor, which has the transaction's bar already.
 */
@Composable
fun ResultsScreen(
    place: Place,
    isAlone: Boolean,
    onClose: () -> Unit,
    onOpenRow: (sourceId: String, row: Int) -> Unit,
    viewModel: ResultsViewModel,
    transactions: TransactionViewModel,
    layouts: RowLayoutViewModel,
    modifier: Modifier = Modifier,
) {
    val query by viewModel.query.collectAsStateWithLifecycle()
    val transaction by transactions.uiState.collectAsStateWithLifecycle()
    val layout by layouts.chosen.collectAsStateWithLifecycle()
    ResultsScreen(
        place = place.copy(database = query.database),
        isAlone = isAlone,
        results = query.results,
        transaction = transaction,
        layout = rowLayout(layout),
        actions =
            ResultsActions(
                onClose = onClose,
                onOpenRow = { rows, row -> onOpenRow(viewModel.sourceOf(rows), row) },
                onChooseLayout = layouts::choose,
                transaction =
                    TransactionActions(transactions::end, transactions::endShown, transactions::dismissRefusal),
            ),
        modifier = modifier,
    )
}

/** What a person can do with results. */
class ResultsActions(
    val onClose: () -> Unit = {},
    val onOpenRow: (QueryRows, row: Int) -> Unit = { _, _ -> },
    val onChooseLayout: (RowLayout) -> Unit = {},
    val transaction: TransactionActions = TransactionActions(),
)

@Composable
fun ResultsScreen(
    place: Place,
    isAlone: Boolean,
    results: QueryResults?,
    transaction: TransactionUiState,
    layout: RowLayout,
    actions: ResultsActions,
    modifier: Modifier = Modifier,
) {
    val snackbar = remember { SnackbarHostState() }
    TransactionEnd(transaction.ended, actions.transaction.onEndShown, snackbar)

    var tab by rememberSaveable(results) { mutableIntStateOf(0) }
    val rows = results?.rows?.getOrNull(tab)
    val grid = rows?.rows?.grid
    val selection = grid?.selection?.collectAsStateWithLifecycle()?.value ?: GridSelection()
    BackHandler(enabled = selection.isSelecting) { grid?.select { it.clear() } }

    Scaffold(
        modifier = modifier,
        topBar = {
            Column {
                if (selection.isSelecting && grid != null) {
                    SelectionBar(grid)
                } else {
                    PageBar(
                        title = if (rows == null) stringResource(R.string.results_title) else rowsText(rows),
                        place = place,
                        detail = results?.elapsed?.text().orEmpty(),
                        onBack = actions.onClose,
                        closes = !isAlone,
                    ) {
                        when {
                            rows != null -> RowLayoutButton(layout, actions.onChooseLayout)
                            results != null -> CopyMessages(results)
                        }
                    }
                }
                if (results != null && results.tabCount > 1) {
                    ResultTabs(results, tab, onPick = { tab = it })
                }
            }
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { insets ->
        Column(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets).fillMaxSize()) {
            if (isAlone) TransactionBar(transaction, actions.transaction)
            when {
                results == null -> {
                    Placeholder(
                        icon = R.drawable.ic_table,
                        title = stringResource(R.string.results_none),
                        body = stringResource(R.string.results_none_body),
                    )
                }

                rows == null -> {
                    Messages(results, onOpen = { tab = results.rows.indexOf(it) }, insets.withoutTop())
                }

                else -> {
                    Rows(rows, layout, { actions.onOpenRow(rows.rows, it) }, insets.withoutTop())
                }
            }
        }
    }
}

/** Rows alone need no tab, and there is always something to see. */
private val QueryResults.hasMessages: Boolean get() = rows.isEmpty() || entries.any { it !is QueryEntry.Rows }

private val QueryResults.tabCount: Int get() = rows.size + if (hasMessages) 1 else 0

@Composable
private fun ResultTabs(
    results: QueryResults,
    selected: Int,
    onPick: (Int) -> Unit,
) = PrimaryScrollableTabRow(selectedTabIndex = selected, edgePadding = 0.dp) {
    repeat(results.tabCount) { index ->
        Tab(
            selected = index == selected,
            onClick = { onPick(index) },
            text = {
                Text(
                    if (index < results.rows.size) {
                        stringResource(R.string.results_tab, index + 1)
                    } else {
                        stringResource(R.string.results_messages)
                    },
                )
            },
        )
    }
}

@Composable
private fun Rows(
    entry: QueryEntry.Rows,
    layout: RowLayout,
    onOpenRow: (row: Int) -> Unit,
    insets: PaddingValues,
) {
    if (entry.count == 0L) {
        Placeholder(
            icon = R.drawable.ic_table,
            title = stringResource(R.string.results_no_rows),
            modifier = Modifier.padding(insets),
        )
        return
    }
    cutText(entry)?.let { Notice(it, MaterialTheme.colorScheme.secondaryContainer) }
    DataRows(entry.rows.grid, layout, onOpenRow, contentPadding = insets)
}

/** What every statement did, in the order they ran. */
@Composable
private fun Messages(
    results: QueryResults,
    onOpen: (QueryEntry.Rows) -> Unit,
    insets: PaddingValues,
) = LazyColumn(Modifier.fillMaxSize(), contentPadding = insets) {
    itemsIndexed(results.entries) { _, entry ->
        ListItem(
            modifier = if (entry is QueryEntry.Rows) Modifier.clickable { onOpen(entry) } else Modifier,
            leadingContent = { Icon(painterResource(entry.icon), contentDescription = null) },
            overlineContent = (entry as? QueryEntry.Message)?.let { { Text(it.severity) } },
            supportingContent = {
                Text(
                    entry.statement.text,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            verticalAlignment = Alignment.Top,
        ) { Text(entryText(entry)) }
    }
    if (results.notRun > 0) {
        item { Text(notRunText(results).orEmpty(), Modifier.padding(16.dp)) }
    }
}

private val QueryEntry.icon: Int
    get() =
        when (this) {
            is QueryEntry.Rows -> R.drawable.ic_table
            is QueryEntry.Done -> R.drawable.ic_check
            is QueryEntry.Message, is QueryEntry.MessagesCut -> R.drawable.ic_info
            is QueryEntry.Failed, is QueryEntry.TimedOut -> R.drawable.ic_error
            is QueryEntry.Stopped -> R.drawable.ic_stop
        }

@Composable
private fun CopyMessages(results: QueryResults) {
    val copier = rememberCopier()
    val text = results.entries.map { entryText(it) }.joinToString("\n")
    BarButton(R.drawable.ic_content_copy, stringResource(R.string.results_copy), onClick = { copier.copyText(text) })
    CopyProblemDialog(copier)
}
