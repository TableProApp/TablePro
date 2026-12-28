package app.tablepro.query

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.browse.BarButton
import app.tablepro.browse.MenuAction
import app.tablepro.browse.PageBar
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.common.floatingButtonRoom
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.withRoomForButton
import app.tablepro.model.query.DeleteQuestion
import app.tablepro.model.query.DeletedQuery
import app.tablepro.model.query.QueriesContent
import app.tablepro.model.query.QueriesUiState
import app.tablepro.model.query.QueriesViewModel
import app.tablepro.model.query.QueryItem
import app.tablepro.model.query.TransactionState

/**
 * The queries of one connection that were not deleted. [current] is the one open beside the list, and [onDelete] closes it.
 */
@Composable
fun QueriesScreen(
    connectionName: String,
    current: String?,
    onOpen: (id: String) -> Unit,
    onDelete: (id: String) -> Unit,
    viewModel: QueriesViewModel,
    modifier: Modifier = Modifier,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    QueriesScreen(
        connectionName = connectionName,
        uiState = uiState,
        actions =
            QueriesActions(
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
    )
}

/** What a person can do in the list. */
class QueriesActions(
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
    connectionName: String,
    uiState: QueriesUiState,
    actions: QueriesActions,
    modifier: Modifier = Modifier,
    current: String? = null,
) {
    val snackbar = remember { SnackbarHostState() }
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    DeletedSnackbar(uiState.deleted, actions, snackbar)
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = { PageBar(stringResource(R.string.workspace_queries), connectionName, scrolling = scrolling) },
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
                    Queries(content.queries, current, actions, insets.withRoomForButton())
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

@Composable
private fun DeletedSnackbar(
    deleted: DeletedQuery?,
    actions: QueriesActions,
    snackbar: SnackbarHostState,
) {
    if (deleted == null) return
    val currentActions by rememberUpdatedState(actions)
    val words = stringResource(R.string.queries_deleted)
    val undo = stringResource(R.string.queries_undo)
    LaunchedEffect(deleted) {
        when (snackbar.showSnackbar(words, actionLabel = undo)) {
            SnackbarResult.ActionPerformed -> currentActions.onUndoDelete()
            SnackbarResult.Dismissed -> currentActions.onDeletedShown()
        }
    }
}

@Composable
private fun Queries(
    queries: List<QueryItem>,
    current: String?,
    actions: QueriesActions,
    insets: PaddingValues,
) = LazyColumn(Modifier.fillMaxSize(), contentPadding = insets) {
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

@Composable
private fun Query(
    query: QueryItem,
    isCurrent: Boolean,
    onOpen: () -> Unit,
    onDelete: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var isMenuOpen by remember { mutableStateOf(false) }
    ListItem(
        selected = isCurrent,
        onClick = onOpen,
        modifier = modifier.onSecondaryClick { isMenuOpen = true },
        leadingContent = { Icon(painterResource(query.icon), contentDescription = null) },
        trailingContent = {
            Box {
                BarButton(
                    R.drawable.ic_more_vert,
                    stringResource(R.string.objects_options, query.title),
                    onClick = { isMenuOpen = true },
                )
                DropdownMenu(expanded = isMenuOpen, onDismissRequest = { isMenuOpen = false }) {
                    val close = { isMenuOpen = false }
                    MenuAction(stringResource(R.string.objects_open), close, onOpen)
                    MenuAction(stringResource(R.string.queries_delete), close, onDelete)
                }
            }
        },
        supportingContent = { Text(query.status()) },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { isMenuOpen = true },
        onLongClickLabel = stringResource(R.string.grid_more),
    ) { Text(query.title, fontFamily = FontFamily.Monospace, maxLines = 2, overflow = TextOverflow.Ellipsis) }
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
        TextButton(
            onClick = onDelete,
            colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
        ) { Text(stringResource(R.string.queries_delete)) }
    },
    dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.query_cancel)) } },
)
