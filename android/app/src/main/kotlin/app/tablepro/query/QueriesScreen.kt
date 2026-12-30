package app.tablepro.query

import android.text.format.DateUtils
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.CancelButton
import app.tablepro.common.DialogButton
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.PageItem
import app.tablepro.common.Placeholder
import app.tablepro.common.UndoSnackbar
import app.tablepro.common.floatingButtonRoom
import app.tablepro.common.forData
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.rememberBarScrolling
import app.tablepro.common.rememberMenuState
import app.tablepro.common.withRoomForButton
import app.tablepro.model.query.DeleteQuestion
import app.tablepro.model.query.QueriesContent
import app.tablepro.model.query.QueriesUiState
import app.tablepro.model.query.QueriesViewModel
import app.tablepro.model.query.QueryItem
import app.tablepro.model.query.TransactionState
import app.tablepro.workspace.bar.WorkspaceBar
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState

/**
 * The queries of one connection that were not deleted. [current] is the one open beside the list, and [onDelete] closes it.
 */
@Composable
fun QueriesScreen(
    bar: WorkspaceBarState,
    on: WorkspaceBarActions,
    onBack: () -> Unit,
    current: String?,
    onOpen: (id: String) -> Unit,
    onDelete: (id: String) -> Unit,
    viewModel: QueriesViewModel,
    modifier: Modifier = Modifier,
    list: LazyListState = rememberLazyListState(),
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    QueriesScreen(
        bar = bar,
        on = on,
        uiState = uiState,
        actions =
            QueriesActions(
                onBack = onBack,
                onOpen = onOpen,
                onNew = { onOpen(viewModel.newId()) },
                onDelete = { if (viewModel.delete(it)) onDelete(it) },
                onConfirmDelete = {
                    viewModel.confirmDelete()
                    onDelete(it)
                },
                onDismissQuestion = viewModel::dismissQuestion,
                onUndoDelete = viewModel::undoDelete,
                onDeletedShown = viewModel::deletedShown,
                onRetry = viewModel::retry,
            ),
        modifier = modifier,
        current = current,
        list = list,
    )
}

/** What a person can do in the list. */
class QueriesActions(
    val onBack: () -> Unit = {},
    val onOpen: (id: String) -> Unit = {},
    val onNew: () -> Unit = {},
    val onDelete: (id: String) -> Unit = {},
    val onConfirmDelete: (id: String) -> Unit = {},
    val onDismissQuestion: () -> Unit = {},
    val onUndoDelete: () -> Unit = {},
    val onDeletedShown: () -> Unit = {},
    val onRetry: () -> Unit = {},
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun QueriesScreen(
    bar: WorkspaceBarState,
    on: WorkspaceBarActions,
    uiState: QueriesUiState,
    actions: QueriesActions,
    modifier: Modifier = Modifier,
    current: String? = null,
    list: LazyListState = rememberLazyListState(),
) {
    val snackbar = remember { SnackbarHostState() }
    val scrolling = rememberBarScrolling(list)
    UndoSnackbar(
        uiState.deleted,
        stringResource(R.string.queries_deleted),
        actions.onUndoDelete,
        actions.onDeletedShown,
        snackbar,
    )
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = { WorkspaceBar(bar, on, actions.onBack, scrolling) },
        snackbarHost = { SnackbarHost(snackbar, Modifier.padding(bottom = floatingButtonRoom())) },
    ) { insets ->
        when (val content = uiState.content) {
            QueriesContent.Loading -> {
                LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(insets))
            }

            is QueriesContent.Failed -> {
                ErrorPlaceholder(
                    stringResource(R.string.queries_failed),
                    content.error,
                    actions.onRetry,
                    Modifier.padding(insets),
                )
            }

            is QueriesContent.Loaded -> {
                if (content.queries.isEmpty()) {
                    Placeholder(
                        icon = R.drawable.ic_queries,
                        title = stringResource(R.string.queries_empty),
                        modifier = Modifier.padding(insets),
                        body = stringResource(R.string.queries_empty_body),
                        actionLabel = stringResource(R.string.query_new),
                        onAction = actions.onNew,
                    )
                } else {
                    Queries(content.queries, current, actions, list, insets.withRoomForButton())
                }
            }
        }
    }
    uiState.question?.let { question ->
        DeleteDialog(
            question,
            onDelete = { actions.onConfirmDelete(question.id) },
            onDismiss = actions.onDismissQuestion,
        )
    }
}

/** Whether the item is in full view, and not behind a bar. */
private fun LazyListState.shows(index: Int): Boolean =
    with(layoutInfo) {
        visibleItemsInfo.any {
            it.index == index && it.offset >= 0 && it.offset + it.size <= viewportEndOffset - afterContentPadding
        }
    }

@Composable
private fun Queries(
    queries: List<QueryItem>,
    current: String?,
    actions: QueriesActions,
    list: LazyListState,
    insets: PaddingValues,
) {
    // Typing in a query takes it to the top, which may be out of sight.
    val place = queries.indexOfFirst { it.id == current }
    LaunchedEffect(current, place) {
        // Until the next frame the list still has the places from before.
        withFrameNanos { }
        if (place >= 0 && !list.shows(place)) list.animateScrollToItem(place)
    }
    LazyColumn(Modifier.fillMaxSize(), list, contentPadding = insets) {
        items(queries, key = { it.id }) { query ->
            Query(
                query,
                isCurrent = query.id == current,
                onOpen = { actions.onOpen(query.id) },
                onDelete = { actions.onDelete(query.id) },
                Modifier.animateItem(),
            )
        }
    }
}

@Composable
private fun Query(
    query: QueryItem,
    isCurrent: Boolean,
    onOpen: () -> Unit,
    onDelete: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val menu = rememberMenuState()
    PageItem(
        isCurrent = isCurrent,
        onClick = onOpen,
        modifier = modifier.onSecondaryClick { menu.isOpen = true },
        leadingContent = { Icon(painterResource(query.icon), contentDescription = null) },
        trailingContent = {
            MoreMenu(label = stringResource(R.string.options_for, query.title), state = menu) { close ->
                MenuAction(stringResource(R.string.open), close, onClick = onOpen)
                MenuAction(stringResource(R.string.queries_delete), close, onClick = onDelete)
            }
        },
        supportingContent = { Text(query.status()) },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { menu.isOpen = true },
        onLongClickLabel = stringResource(R.string.show_options),
    ) { Text(query.title, style = LocalTextStyle.current.forData(), maxLines = 2, overflow = TextOverflow.Ellipsis) }
}

private val QueryItem.icon: Int get() = if (isRunning) R.drawable.ic_play else R.drawable.ic_queries

@Composable
private fun QueryItem.status(): String =
    when {
        isRunning -> stringResource(R.string.query_running)
        transaction != TransactionState.None -> stringResource(R.string.transaction_open)
        else -> editedText(editedAtMs)
    }

@Composable
private fun editedText(atMs: Long): String {
    val now = System.currentTimeMillis()
    if (now - atMs < DateUtils.MINUTE_IN_MILLIS) return stringResource(R.string.queries_edited_now)
    val ago = DateUtils.getRelativeTimeSpanString(atMs, now, DateUtils.MINUTE_IN_MILLIS)
    return stringResource(R.string.queries_edited, ago)
}

@Composable
private fun DeleteDialog(
    question: DeleteQuestion,
    onDelete: () -> Unit,
    onDismiss: () -> Unit,
) = AlertDialog(
    onDismissRequest = onDismiss,
    title = { Text(stringResource(R.string.queries_delete_title)) },
    text = {
        Text(
            stringResource(
                if (question.isRunning) R.string.queries_delete_running else R.string.queries_delete_transaction,
            ),
        )
    },
    confirmButton = {
        DialogButton(stringResource(R.string.queries_delete), onDelete, isDestructive = true)
    },
    dismissButton = { CancelButton(onDismiss) },
)
