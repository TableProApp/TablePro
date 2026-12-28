package app.tablepro.workspace

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.ui.res.stringResource
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.navigation3.runtime.EntryProviderScope
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavKey
import app.tablepro.R
import app.tablepro.browse.RowScreen
import app.tablepro.browse.rememberUnsavedChanges
import app.tablepro.common.Placeholder
import app.tablepro.common.isWideWindow
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.RowViewModel
import app.tablepro.model.query.QueriesViewModel
import app.tablepro.model.query.QueryKey
import app.tablepro.model.query.QueryViewModel
import app.tablepro.model.query.ResultsViewModel
import app.tablepro.model.query.TransactionViewModel
import app.tablepro.navigation.Panes
import app.tablepro.navigation.Query
import app.tablepro.navigation.QueryList
import app.tablepro.navigation.Results
import app.tablepro.navigation.Row
import app.tablepro.navigation.closeAfter
import app.tablepro.navigation.hasPaneBeside
import app.tablepro.navigation.isListShown
import app.tablepro.navigation.leaveAll
import app.tablepro.navigation.openFrom
import app.tablepro.query.QueriesScreen
import app.tablepro.query.QueryScreen
import app.tablepro.query.ResultsScreen

/** The Queries section: the list, the editor, what a run gave, and one row of it. */
internal class QueryPages(
    private val shared: SharedWorkspace,
    private val backStack: NavBackStack<NavKey>,
    private val onBack: () -> Unit,
) {
    private val panes = Panes(WorkspaceSection.Queries)
    private val connectionId = shared.connectionId

    fun entries(scope: EntryProviderScope<NavKey>): Unit =
        with(scope) {
            entry<QueryList>(metadata = panes.list { NothingOpen() }) { Queries() }
            entry<Query>(metadata = panes.detail()) { Editor(it) }
            entry<Results>(metadata = panes.extra()) { ResultsPage(it) }
            entry<Row>(metadata = panes.extra()) { RowPage(it) }
        }

    fun open(id: String) = backStack.openFrom(QueryList, Query(id))

    @Composable
    private fun Queries() =
        QueriesScreen(
            bar = shared.bar,
            on = shared.on,
            onBack = onBack,
            current = (backStack.getOrNull(1) as? Query)?.id.takeIf { hasPaneBeside() },
            onOpen = ::open,
            onDelete = { backStack.leaveAll(Query(it)) },
            viewModel =
                hiltViewModel<QueriesViewModel, QueriesViewModel.Factory> { it.create(connectionId) },
            list = shared.lists.getValue(WorkspaceSection.Queries),
        )

    @Composable
    private fun Editor(query: Query) {
        val results = Results(query.id)
        QueryScreen(
            place = shared.place(),
            database = shared.objects.queryDatabase,
            isWide = isWideWindow(),
            onBack = leaving(query),
            onShowResults = { backStack.openFrom(query, results) },
            areResultsShown = hasPaneBeside() && results in backStack,
            viewModel =
                hiltViewModel<QueryViewModel, QueryViewModel.Factory> { it.create(key(query.id)) },
            transactions = transactions(query.id),
            asked = hiltViewModel(),
            text = hiltViewModel(),
        )
    }

    @Composable
    private fun ResultsPage(results: Results) =
        ResultsScreen(
            place = shared.place(),
            isAlone = !hasPaneBeside(),
            onClose = { backStack.leaveAll(results) },
            onOpenRow = { sourceId, place ->
                backStack.openFrom(results, Row(table = null, sourceId, PageView(), place))
            },
            viewModel =
                hiltViewModel<ResultsViewModel, ResultsViewModel.Factory> { it.create(key(results.queryId)) },
            transactions = transactions(results.queryId),
            layouts = hiltViewModel(),
        )

    /** Nothing can be typed in a row of a result, so there is nothing to lose. */
    @Composable
    private fun RowPage(row: Row) {
        // Back in a wide window skips to the first step that shows other panes, and the results are in this one's place.
        BackHandler(enabled = hasPaneBeside()) { backStack.leaveAll(row) }
        RowScreen(
            tableName = "",
            place = shared.place(),
            unsaved = rememberUnsavedChanges(),
            isBeside = hasPaneBeside(),
            onClose = { backStack.leaveAll(row) },
            viewModel =
                hiltViewModel<RowViewModel, RowViewModel.Factory> { it.create(row.address(connectionId)) },
        )
    }

    @Composable
    private fun NothingOpen() =
        Placeholder(icon = R.drawable.ic_queries, title = stringResource(R.string.queries_none_open))

    @Composable
    private fun transactions(queryId: String): TransactionViewModel =
        hiltViewModel<TransactionViewModel, TransactionViewModel.Factory> { it.create(key(queryId)) }

    /** Beside its list, a query has nowhere to go back to. With results beside it, back closes those first. */
    @Composable
    private fun leaving(query: Query): (() -> Unit)? {
        if (isListShown()) return null
        return { if (backStack.last() == query) backStack.leaveAll(query) else backStack.closeAfter(query) }
    }

    private fun key(id: String) = QueryKey(connectionId, id)
}
