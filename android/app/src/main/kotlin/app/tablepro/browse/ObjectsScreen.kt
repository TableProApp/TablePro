package app.tablepro.browse

import android.icu.text.NumberFormat
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.ListHeading
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.PageBar
import app.tablepro.common.Placeholder
import app.tablepro.common.SearchField
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.rememberIsLate
import app.tablepro.common.rememberMenuState
import app.tablepro.common.sides
import app.tablepro.common.withRoomForButton
import app.tablepro.common.withoutTop
import app.tablepro.ffi.ObjectEntry
import app.tablepro.grid.rememberCopier
import app.tablepro.model.browse.ObjectList
import app.tablepro.model.browse.ObjectsUiState
import app.tablepro.model.browse.ObjectsViewModel
import app.tablepro.model.browse.Places
import app.tablepro.workspace.bar.WorkspaceBar
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState

/** What a person can do in the list, beside opening something. */
class ObjectsActions(
    val onSearch: (String) -> Unit = {},
    val onRefresh: () -> Unit = {},
    val onRetry: () -> Unit = {},
    val onDismissError: () -> Unit = {},
)

/** Everything the place picked in the bar holds. [current] is what is open beside the list. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ObjectsScreen(
    bar: WorkspaceBarState,
    on: WorkspaceBarActions,
    uiState: ObjectsUiState,
    actions: ObjectsActions,
    onBack: () -> Unit,
    onOpen: (ObjectEntry) -> Unit,
    modifier: Modifier = Modifier,
    current: ObjectEntry? = null,
) {
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            WorkspaceBar(
                bar,
                on,
                onBack,
                scrolling,
                items = { close ->
                    MenuAction(stringResource(R.string.objects_refresh), close, onClick = actions.onRefresh)
                },
            )
        },
    ) { insets ->
        val sides = insets.withoutTop()
        Column(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets).imePadding()) {
            when (val list = uiState.list) {
                ObjectList.Loading -> {
                    LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(sides))
                }

                ObjectList.NoPlace -> {
                    NoPlace(uiState, onChoose = { on.onChoose(true) }, Modifier.padding(sides))
                }

                is ObjectList.Failed -> {
                    ErrorPlaceholder(
                        stringResource(R.string.objects_failed),
                        list.error,
                        actions.onRetry,
                        Modifier.padding(sides),
                    )
                }

                is ObjectList.Loaded -> {
                    PullToRefreshBox(list.isRefreshing, actions.onRefresh) {
                        Objects(uiState, list, current, actions, onOpen, sides.withRoomForButton())
                    }
                }
            }
        }
    }
}

@Composable
private fun NoPlace(
    uiState: ObjectsUiState,
    onChoose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val isDatabase = uiState.schemas == null
    Placeholder(
        icon = R.drawable.ic_database,
        title = stringResource(if (isDatabase) R.string.objects_no_database else R.string.objects_no_schema),
        modifier = modifier,
        body = stringResource(R.string.objects_no_place_body),
        actionLabel =
            stringResource(if (isDatabase) R.string.objects_choose_database else R.string.objects_choose_schema),
        onAction = onChoose,
    )
}

@Composable
private fun Objects(
    uiState: ObjectsUiState,
    list: ObjectList.Loaded,
    current: ObjectEntry?,
    actions: ObjectsActions,
    onOpen: (ObjectEntry) -> Unit,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    val hasKeys = uiState.hasKeys
    if (list.isEmpty) {
        Placeholder(
            icon = if (hasKeys) R.drawable.ic_key else R.drawable.ic_objects,
            title = stringResource(if (hasKeys) R.string.objects_no_keys else R.string.objects_empty),
            modifier = modifier.padding(insets),
            body = if (hasKeys) null else stringResource(R.string.objects_empty_body),
        )
        return
    }
    val isSlow = list.isSearching && rememberIsLate()
    val search = rememberTextFieldState(uiState.search)
    LazyColumn(modifier.fillMaxSize(), contentPadding = insets) {
        list.refreshError?.let { error ->
            item(key = "error", contentType = "error") {
                ErrorNotice(
                    stringResource(R.string.objects_refresh_failed),
                    error,
                    actionLabel = stringResource(R.string.retry),
                    onAction = actions.onRetry,
                    onClose = actions.onDismissError,
                )
            }
        }
        item(key = "search", contentType = "search") {
            SearchField(
                search,
                stringResource(if (hasKeys) R.string.objects_search_keys else R.string.objects_search),
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                actions.onSearch,
            )
            if (isSlow) SearchingLine()
        }
        if (list.isCut) {
            item(key = "cut", contentType = "none") {
                Text(
                    stringResource(R.string.objects_keys_cut),
                    Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
        if (list.sections.isEmpty() && !list.isSearching) {
            item(key = "none", contentType = "none") {
                Text(
                    stringResource(R.string.nothing_matches, uiState.search.trim()),
                    Modifier.padding(horizontal = 16.dp, vertical = 24.dp),
                )
            }
        }
        sections(list, current, onOpen)
    }
}

@Composable
private fun SearchingLine() {
    val label = stringResource(R.string.objects_searching)
    LinearProgressIndicator(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp).semantics { contentDescription = label },
    )
}

private fun LazyListScope.sections(
    list: ObjectList.Loaded,
    current: ObjectEntry?,
    onOpen: (ObjectEntry) -> Unit,
) = list.sections.forEach { section ->
    item(key = section.kind, contentType = "heading") {
        ListHeading(
            stringResource(section.kind.label),
            count = remember(section.objects.size) { NumberFormat.getInstance().format(section.objects.size) },
        )
    }
    // Functions can share a name, so the place in the list is part of the key.
    items(section.objects.size, contentType = { "object" }) { index ->
        val entry = section.objects[index]
        val keyKind = section.keyKinds?.let { stringResource(it[index].label) }
        ObjectItem(entry, isCurrent = entry == current, keyKind, onOpen = { onOpen(entry) })
    }
}

@Composable
private fun ObjectItem(
    entry: ObjectEntry,
    isCurrent: Boolean,
    keyKind: String?,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val menu = rememberMenuState()
    val copier = rememberCopier()
    val details = keyKind ?: entry.parentTable?.let { stringResource(R.string.objects_on_table, it) }
    ListItem(
        selected = isCurrent,
        onClick = onOpen,
        modifier = modifier.onSecondaryClick { menu.isOpen = true },
        leadingContent = { Icon(painterResource(entry.kind.icon), contentDescription = null) },
        trailingContent = {
            MoreMenu(label = stringResource(R.string.options_for, entry.name), state = menu) { close ->
                MenuAction(stringResource(R.string.open), close, onClick = onOpen)
                MenuAction(stringResource(R.string.grid_copy_name), close) { copier.copyText(entry.name) }
            }
        },
        supportingContent =
            details?.let { { Text(it, maxLines = 1) } },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { menu.isOpen = true },
        onLongClickLabel = stringResource(R.string.more_options),
    ) { Text(entry.name, maxLines = 2, overflow = TextOverflow.Ellipsis) }
}
