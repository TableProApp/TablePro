package app.tablepro.history

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.CancelButton
import app.tablepro.common.DialogButton
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.ListHeading
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.Placeholder
import app.tablepro.common.SEPARATOR
import app.tablepro.common.SearchField
import app.tablepro.common.UndoSnackbar
import app.tablepro.common.aboveKeyboard
import app.tablepro.common.floatingButtonRoom
import app.tablepro.common.forData
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.rememberBarScrolling
import app.tablepro.common.rememberMenuState
import app.tablepro.common.withRoomForButton
import app.tablepro.common.withoutTop
import app.tablepro.grid.rememberCopier
import app.tablepro.model.history.HistoryContent
import app.tablepro.model.history.HistoryFilter
import app.tablepro.model.history.HistoryItem
import app.tablepro.model.history.HistoryUiState
import app.tablepro.model.history.HistoryViewModel
import app.tablepro.model.history.RunOutcome
import app.tablepro.query.countText
import app.tablepro.query.text
import app.tablepro.workspace.bar.WorkspaceBar
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState
import java.time.LocalDate
import java.time.ZoneId

/** What was run on one connection. A tap opens a statement in the editor and never runs it. */
@Composable
fun HistoryScreen(
    bar: WorkspaceBarState,
    on: WorkspaceBarActions,
    onBack: () -> Unit,
    onOpen: (queryId: String) -> Unit,
    viewModel: HistoryViewModel,
    modifier: Modifier = Modifier,
    list: LazyListState = rememberLazyListState(),
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val currentOnOpen by rememberUpdatedState(onOpen)
    uiState.opened?.let {
        LaunchedEffect(it) {
            viewModel.openShown()
            currentOnOpen(it)
        }
    }
    // Out of sight, nobody takes it back any more.
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { viewModel.deletedShown() }
    HistoryScreen(
        bar = bar,
        on = on,
        uiState = uiState,
        actions =
            HistoryActions(
                onBack = onBack,
                onSearch = viewModel::search,
                onOnlyFailed = viewModel::showOnlyFailed,
                onOpen = viewModel::open,
                onDelete = viewModel::delete,
                onUndoDelete = viewModel::undoDelete,
                onDeletedShown = viewModel::deletedShown,
                onClear = viewModel::clear,
                onRetry = viewModel::retry,
                onLoadMore = viewModel::loadMore,
                onDismissFailure = viewModel::dismissFailure,
            ),
        modifier = modifier,
        list = list,
    )
}

/** What a person can do in the history. */
class HistoryActions(
    val onBack: () -> Unit = {},
    val onSearch: (String) -> Unit = {},
    val onOnlyFailed: (Boolean) -> Unit = {},
    val onOpen: (sql: String) -> Unit = {},
    val onDelete: (id: Long) -> Unit = {},
    val onUndoDelete: () -> Unit = {},
    val onDeletedShown: () -> Unit = {},
    val onClear: () -> Unit = {},
    val onRetry: () -> Unit = {},
    val onLoadMore: () -> Unit = {},
    val onDismissFailure: () -> Unit = {},
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HistoryScreen(
    bar: WorkspaceBarState,
    on: WorkspaceBarActions,
    uiState: HistoryUiState,
    actions: HistoryActions,
    modifier: Modifier = Modifier,
    list: LazyListState = rememberLazyListState(),
) {
    val scrolling = rememberBarScrolling(list)
    val snackbar = remember { SnackbarHostState() }
    UndoSnackbar(
        uiState.deleted,
        stringResource(R.string.history_deleted),
        actions.onUndoDelete,
        actions.onDeletedShown,
        snackbar,
    )
    var asksToClear by rememberSaveable { mutableStateOf(false) }
    val search = rememberTextFieldState(uiState.filter.text)
    val content = uiState.content
    val hasEntries = content is HistoryContent.Loaded && content.days.isNotEmpty()
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            WorkspaceBar(
                bar,
                on,
                actions.onBack,
                scrolling,
                items = { close ->
                    if (hasEntries || !uiState.filter.isEmpty) {
                        MenuAction(stringResource(R.string.history_clear), close) { asksToClear = true }
                    }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar, Modifier.padding(bottom = floatingButtonRoom())) },
    ) { insets ->
        val sides = insets.withoutTop().aboveKeyboard()
        Column(Modifier.padding(top = insets.calculateTopPadding()).imePadding()) {
            uiState.failure?.let {
                ErrorNotice(stringResource(R.string.history_change_failed), it, onClose = actions.onDismissFailure)
            }
            if (hasEntries || !uiState.filter.isEmpty) Filters(uiState.filter, search, actions)
            when (content) {
                HistoryContent.Loading -> {
                    LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(sides))
                }

                is HistoryContent.Failed -> {
                    ErrorPlaceholder(
                        stringResource(R.string.history_failed),
                        content.error,
                        actions.onRetry,
                        Modifier.padding(sides),
                    )
                }

                is HistoryContent.Loaded -> {
                    when {
                        hasEntries -> {
                            Entries(content, actions, list, sides.withRoomForButton())
                        }

                        uiState.filter.isEmpty -> {
                            NothingRan(Modifier.padding(sides))
                        }

                        else -> {
                            NothingMatches(
                                onShowAll = {
                                    search.clearText()
                                    actions.onOnlyFailed(false)
                                },
                                Modifier.padding(sides),
                            )
                        }
                    }
                }
            }
        }
    }
    if (asksToClear) {
        ClearDialog(
            bar.connection?.name.orEmpty(),
            onClear = {
                asksToClear = false
                actions.onClear()
            },
            onDismiss = { asksToClear = false },
        )
    }
}

@Composable
private fun Filters(
    filter: HistoryFilter,
    search: TextFieldState,
    actions: HistoryActions,
) = Column(Modifier.padding(horizontal = 16.dp)) {
    SearchField(
        search,
        stringResource(R.string.history_search),
        Modifier.fillMaxWidth().padding(vertical = 8.dp),
        actions.onSearch,
    )
    FilterChip(
        selected = filter.onlyFailed,
        onClick = { actions.onOnlyFailed(!filter.onlyFailed) },
        label = { Text(stringResource(R.string.history_only_failed)) },
        leadingIcon =
            if (filter.onlyFailed) {
                {
                    Icon(
                        painterResource(R.drawable.ic_check),
                        contentDescription = null,
                        Modifier.size(FilterChipDefaults.IconSize),
                    )
                }
            } else {
                null
            },
    )
}

@Composable
private fun NothingRan(modifier: Modifier = Modifier) =
    Placeholder(
        icon = R.drawable.ic_history,
        title = stringResource(R.string.history_empty),
        modifier = modifier,
        body = stringResource(R.string.history_empty_body),
    )

@Composable
private fun NothingMatches(
    onShowAll: () -> Unit,
    modifier: Modifier = Modifier,
) = Placeholder(
    icon = R.drawable.ic_search,
    title = stringResource(R.string.history_no_match),
    modifier = modifier,
    actionLabel = stringResource(R.string.history_clear_filter),
    onAction = onShowAll,
)

@Composable
private fun Entries(
    content: HistoryContent.Loaded,
    actions: HistoryActions,
    list: LazyListState,
    insets: PaddingValues,
) {
    val currentOnLoadMore by rememberUpdatedState(actions.onLoadMore)
    LazyColumn(Modifier.fillMaxSize(), list, contentPadding = insets) {
        content.days.forEach { day ->
            item(key = day.date.toEpochDay(), contentType = "day") { ListHeading(dayText(day.date)) }
            items(day.entries, key = { "entry ${it.id}" }, contentType = { "entry" }) { entry ->
                Entry(
                    entry,
                    onOpen = { actions.onOpen(entry.sql) },
                    onDelete = { actions.onDelete(entry.id) },
                    Modifier.animateItem(),
                )
            }
        }
        if (content.hasMore) {
            // On the screen, it is the end of the list, and the next entries take its place.
            item(key = "more", contentType = "more") { LaunchedEffect(content) { currentOnLoadMore() } }
        }
    }
}

@Composable
private fun Entry(
    entry: HistoryItem,
    onOpen: () -> Unit,
    onDelete: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val menu = rememberMenuState()
    val copier = rememberCopier()
    val hasFailed = entry.outcome != RunOutcome.Succeeded && entry.outcome != RunOutcome.Stopped
    ListItem(
        onClick = onOpen,
        modifier = modifier.onSecondaryClick { menu.isOpen = true },
        leadingContent = {
            Icon(
                painterResource(if (hasFailed) R.drawable.ic_error else R.drawable.ic_history),
                contentDescription = null,
                tint = if (hasFailed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        trailingContent = {
            MoreMenu(label = stringResource(R.string.options_for, entry.sql.take(MAX_LABEL)), state = menu) { close ->
                MenuAction(stringResource(R.string.history_open), close, onClick = onOpen)
                MenuAction(stringResource(R.string.copy), close) { copier.copyText(entry.sql) }
                MenuAction(stringResource(R.string.delete), close, onClick = onDelete)
            }
        },
        supportingContent = {
            Column {
                Text(entry.facts())
                entry.outcome.words()?.let { Text(it, maxLines = 2, overflow = TextOverflow.Ellipsis) }
            }
        },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { menu.isOpen = true },
        onLongClickLabel = stringResource(R.string.show_options),
    ) { Text(entry.sql, style = LocalTextStyle.current.forData(), maxLines = 3, overflow = TextOverflow.Ellipsis) }
}

/** When it ran, how it ended, how long it took and how many rows it was about. */
@Composable
private fun HistoryItem.facts(): String =
    listOfNotNull(
        DateUtils.formatDateTime(LocalContext.current, ranAtMs, DateUtils.FORMAT_SHOW_TIME),
        when (outcome) {
            RunOutcome.Succeeded -> null
            RunOutcome.Stopped -> stringResource(R.string.query_stopped)
            RunOutcome.TimedOut -> stringResource(R.string.history_entry_timed_out)
            RunOutcome.Unknown -> stringResource(R.string.history_entry_unknown)
            is RunOutcome.Failed -> stringResource(R.string.history_entry_failed)
        },
        took?.text(),
        rowsAffected?.let { countText(R.plurals.query_rows_changed, it) },
    ).joinToString(SEPARATOR)

/** What there is to say about a run that failed. */
@Composable
private fun RunOutcome.words(): String? =
    when (this) {
        is RunOutcome.Failed -> message
        RunOutcome.Unknown -> stringResource(R.string.history_entry_unknown_body)
        RunOutcome.Succeeded, RunOutcome.Stopped, RunOutcome.TimedOut -> null
    }

@Composable
private fun dayText(date: LocalDate): String {
    val today = LocalDate.now()
    return when (date) {
        today -> {
            stringResource(R.string.history_today)
        }

        today.minusDays(1) -> {
            stringResource(R.string.history_yesterday)
        }

        else -> {
            val start = date.atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()
            DateUtils.formatDateTime(
                LocalContext.current,
                start,
                DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_WEEKDAY,
            )
        }
    }
}

@Composable
private fun ClearDialog(
    connectionName: String,
    onClear: () -> Unit,
    onDismiss: () -> Unit,
) = AlertDialog(
    onDismissRequest = onDismiss,
    title = { Text(stringResource(R.string.history_clear_title, connectionName)) },
    text = { Text(stringResource(R.string.history_clear_body)) },
    confirmButton = {
        DialogButton(stringResource(R.string.history_clear), onClear, isDestructive = true)
    },
    dismissButton = { CancelButton(onDismiss) },
)

/** TalkBack reads this much of a statement to say whose menu it is. */
private const val MAX_LABEL = 80
