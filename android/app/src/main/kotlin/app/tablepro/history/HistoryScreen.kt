package app.tablepro.history

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.browse.BarButton
import app.tablepro.browse.ListHeading
import app.tablepro.browse.MenuAction
import app.tablepro.browse.MoreMenu
import app.tablepro.browse.PageBar
import app.tablepro.browse.SearchField
import app.tablepro.browse.withoutTop
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.withRoomForButton
import app.tablepro.ffi.HistoryOutcomeTag
import app.tablepro.grid.rememberCopier
import app.tablepro.model.history.HistoryContent
import app.tablepro.model.history.HistoryFilter
import app.tablepro.model.history.HistoryItem
import app.tablepro.model.history.HistoryUiState
import app.tablepro.model.history.HistoryViewModel
import app.tablepro.query.countText
import app.tablepro.query.text
import java.time.LocalDate
import java.time.ZoneId

/** What was run on one connection. A tap opens a statement in the editor and never runs it. */
@Composable
fun HistoryScreen(
    connectionName: String,
    onOpen: (queryId: String) -> Unit,
    viewModel: HistoryViewModel,
    modifier: Modifier = Modifier,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val currentOnOpen by rememberUpdatedState(onOpen)
    uiState.opened?.let {
        LaunchedEffect(it) {
            viewModel.openShown()
            currentOnOpen(it)
        }
    }
    HistoryScreen(
        connectionName = connectionName,
        uiState = uiState,
        actions =
            HistoryActions(
                onSearch = viewModel::search,
                onOnlyFailed = viewModel::showOnlyFailed,
                onOpen = viewModel::open,
                onDelete = viewModel::delete,
                onClear = viewModel::clear,
                onRetry = viewModel::retry,
                onLoadMore = viewModel::loadMore,
                onDismissFailure = viewModel::dismissFailure,
            ),
        modifier = modifier,
    )
}

/** What a person can do in the history. */
class HistoryActions(
    val onSearch: (String) -> Unit = {},
    val onOnlyFailed: (Boolean) -> Unit = {},
    val onOpen: (sql: String) -> Unit = {},
    val onDelete: (id: Long) -> Unit = {},
    val onClear: () -> Unit = {},
    val onRetry: () -> Unit = {},
    val onLoadMore: () -> Unit = {},
    val onDismissFailure: () -> Unit = {},
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HistoryScreen(
    connectionName: String,
    uiState: HistoryUiState,
    actions: HistoryActions,
    modifier: Modifier = Modifier,
) {
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    var asksToClear by rememberSaveable { mutableStateOf(false) }
    val content = uiState.content
    val hasEntries = content is HistoryContent.Loaded && content.days.isNotEmpty()
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            PageBar(stringResource(R.string.workspace_history), connectionName, scrolling = scrolling) {
                if (hasEntries || !uiState.filter.isEmpty) {
                    MoreMenu { close ->
                        MenuAction(stringResource(R.string.history_clear), close) { asksToClear = true }
                    }
                }
            }
        },
    ) { insets ->
        val sides = insets.withoutTop()
        Column(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets)) {
            uiState.failure?.let {
                ErrorNotice(stringResource(R.string.history_change_failed), it, onClose = actions.onDismissFailure)
            }
            if (hasEntries || !uiState.filter.isEmpty) Filters(uiState.filter, actions)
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
                        hasEntries -> Entries(content, actions, sides.withRoomForButton())
                        uiState.filter.isEmpty -> NothingRan(Modifier.padding(sides))
                        else -> NothingMatches(actions, Modifier.padding(sides))
                    }
                }
            }
        }
    }
    if (asksToClear) {
        ClearDialog(
            connectionName,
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
    actions: HistoryActions,
) = Column(Modifier.padding(horizontal = 16.dp)) {
    SearchField(
        filter.text,
        actions.onSearch,
        stringResource(R.string.history_search),
        Modifier.fillMaxWidth().padding(vertical = 8.dp),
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
    actions: HistoryActions,
    modifier: Modifier = Modifier,
) = Placeholder(
    icon = R.drawable.ic_search,
    title = stringResource(R.string.history_no_match),
    modifier = modifier,
    actionLabel = stringResource(R.string.history_clear_filter),
    onAction = {
        actions.onSearch("")
        actions.onOnlyFailed(false)
    },
)

@Composable
private fun Entries(
    content: HistoryContent.Loaded,
    actions: HistoryActions,
    insets: PaddingValues,
) {
    val currentOnLoadMore by rememberUpdatedState(actions.onLoadMore)
    LazyColumn(Modifier.fillMaxSize(), contentPadding = insets) {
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
    var isMenuOpen by remember { mutableStateOf(false) }
    val copier = rememberCopier()
    val hasFailed = entry.outcome is HistoryOutcomeTag.Failed
    ListItem(
        onClick = onOpen,
        modifier = modifier.onSecondaryClick { isMenuOpen = true },
        leadingContent = {
            Icon(
                painterResource(if (hasFailed) R.drawable.ic_error else R.drawable.ic_history),
                contentDescription = null,
                tint = if (hasFailed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        trailingContent = {
            Box {
                BarButton(
                    R.drawable.ic_more_vert,
                    stringResource(R.string.objects_options, entry.sql.take(MAX_LABEL)),
                    onClick = { isMenuOpen = true },
                )
                DropdownMenu(expanded = isMenuOpen, onDismissRequest = { isMenuOpen = false }) {
                    val close = { isMenuOpen = false }
                    MenuAction(stringResource(R.string.history_open), close, onOpen)
                    MenuAction(stringResource(R.string.history_copy), close) { copier.copyText(entry.sql) }
                    MenuAction(stringResource(R.string.history_delete), close, onDelete)
                }
            }
        },
        supportingContent = {
            Column {
                Text(entry.facts())
                (entry.outcome as? HistoryOutcomeTag.Failed)?.let {
                    Text(it.message, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
        },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { isMenuOpen = true },
        onLongClickLabel = stringResource(R.string.grid_more),
    ) { Text(entry.sql, fontFamily = FontFamily.Monospace, maxLines = 3, overflow = TextOverflow.Ellipsis) }
}

/** When it ran, how it ended, how long it took and how many rows it was about. */
@Composable
private fun HistoryItem.facts(): String =
    listOfNotNull(
        DateUtils.formatDateTime(LocalContext.current, ranAtMs, DateUtils.FORMAT_SHOW_TIME),
        when (outcome) {
            HistoryOutcomeTag.Succeeded -> null
            HistoryOutcomeTag.Cancelled -> stringResource(R.string.query_stopped)
            is HistoryOutcomeTag.Failed -> stringResource(R.string.history_entry_failed)
        },
        took?.text(),
        rowsAffected?.let { countText(R.plurals.query_rows_changed, it) },
    ).joinToString(" · ")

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
        TextButton(
            onClick = onClear,
            colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
        ) { Text(stringResource(R.string.history_clear)) }
    },
    dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.query_cancel)) } },
)

/** TalkBack reads this much of a statement to say whose menu it is. */
private const val MAX_LABEL = 80
