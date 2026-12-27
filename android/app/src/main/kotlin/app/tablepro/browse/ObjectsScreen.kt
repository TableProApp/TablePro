package app.tablepro.browse

import android.icu.text.NumberFormat
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.AssistChip
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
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
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.withRoomForButton
import app.tablepro.ffi.ObjectEntry
import app.tablepro.grid.rememberCopier
import app.tablepro.model.browse.ObjectList
import app.tablepro.model.browse.ObjectsUiState
import app.tablepro.model.browse.ObjectsViewModel
import app.tablepro.model.browse.Places

/** [current] is what is open beside the list. */
@Composable
fun ObjectsScreen(
    connectionName: String,
    current: ObjectEntry?,
    onBack: () -> Unit,
    onDisconnect: () -> Unit,
    onOpen: (database: String?, ObjectEntry) -> Unit,
    viewModel: ObjectsViewModel,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    ObjectsScreen(
        connectionName = connectionName,
        uiState = uiState,
        current = current,
        actions =
            ObjectsActions(
                onBack = onBack,
                onOpen = { onOpen(viewModel.database, it) },
                onSearch = viewModel::search,
                onOpenDatabase = viewModel::openDatabase,
                onOpenSchema = viewModel::openSchema,
                onRefresh = viewModel::refresh,
                onDisconnect = onDisconnect,
                onRetry = viewModel::retry,
                onDismissError = viewModel::dismissError,
            ),
    )
}

/** What a person can do in the list. */
class ObjectsActions(
    val onBack: () -> Unit = {},
    val onOpen: (ObjectEntry) -> Unit = {},
    val onSearch: (String) -> Unit = {},
    val onOpenDatabase: (String) -> Unit = {},
    val onOpenSchema: (String) -> Unit = {},
    val onRefresh: () -> Unit = {},
    val onDisconnect: () -> Unit = {},
    val onRetry: () -> Unit = {},
    val onDismissError: () -> Unit = {},
)

private enum class PlaceKind { Database, Schema }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ObjectsScreen(
    connectionName: String,
    uiState: ObjectsUiState,
    actions: ObjectsActions,
    modifier: Modifier = Modifier,
    current: ObjectEntry? = null,
) {
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    var choosing by rememberSaveable { mutableStateOf<PlaceKind?>(null) }
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            PageBar(connectionName, subtitle = "", onBack = actions.onBack, scrolling = scrolling) {
                BarButton(R.drawable.ic_refresh, stringResource(R.string.objects_refresh), actions.onRefresh)
                MoreMenu { close ->
                    MenuAction(stringResource(R.string.workspace_disconnect), close, actions.onDisconnect)
                }
            }
        },
    ) { insets ->
        val sides = insets.withoutTop()
        Column(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets)) {
            PlaceChips(uiState, onChoose = { choosing = it })
            when (val list = uiState.list) {
                ObjectList.Loading -> {
                    LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(sides))
                }

                ObjectList.NoPlace -> {
                    NoPlace(uiState, onChoose = { choosing = it }, Modifier.padding(sides))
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
                        Objects(uiState.search, list, current, actions, sides.withRoomForButton())
                    }
                }
            }
        }
    }
    when (choosing) {
        PlaceKind.Database -> {
            uiState.databases?.let {
                PlaceSheet(
                    stringResource(R.string.objects_choose_database),
                    it,
                    onPick = actions.onOpenDatabase,
                    onClose = { choosing = null },
                )
            }
        }

        PlaceKind.Schema -> {
            uiState.schemas?.let {
                PlaceSheet(
                    stringResource(R.string.objects_choose_schema),
                    it,
                    onPick = actions.onOpenSchema,
                    onClose = { choosing = null },
                )
            }
        }

        null -> {}
    }
}

/** Where the list is from, for an engine that has more than one place. */
@Composable
private fun PlaceChips(
    uiState: ObjectsUiState,
    onChoose: (PlaceKind) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (uiState.databases == null && uiState.schemas == null) return
    FlowRow(modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        uiState.databases?.let {
            PlaceChip(it, R.string.objects_database, R.string.objects_database_is) { onChoose(PlaceKind.Database) }
        }
        uiState.schemas?.let {
            PlaceChip(it, R.string.objects_schema, R.string.objects_schema_is) { onChoose(PlaceKind.Schema) }
        }
    }
}

@Composable
private fun PlaceChip(
    places: Places,
    none: Int,
    some: Int,
    onClick: () -> Unit,
) {
    val name = places.current
    val label = if (name == null) stringResource(none) else stringResource(some, name)
    AssistChip(
        onClick = onClick,
        label = {
            Text(
                name ?: label,
                Modifier.semantics { contentDescription = label },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingIcon = {
            Icon(painterResource(R.drawable.ic_arrow_drop_down), contentDescription = null)
        },
    )
}

@Composable
private fun NoPlace(
    uiState: ObjectsUiState,
    onChoose: (PlaceKind) -> Unit,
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
        onAction = { onChoose(if (isDatabase) PlaceKind.Database else PlaceKind.Schema) },
    )
}

@Composable
private fun Objects(
    search: String,
    list: ObjectList.Loaded,
    current: ObjectEntry?,
    actions: ObjectsActions,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    if (list.total == 0) {
        Placeholder(
            icon = R.drawable.ic_objects,
            title = stringResource(R.string.objects_empty),
            modifier = modifier.padding(insets),
            body = stringResource(R.string.objects_empty_body),
        )
        return
    }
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
                actions.onSearch,
                stringResource(R.string.objects_search),
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            )
        }
        if (list.sections.isEmpty()) {
            item(key = "none", contentType = "none") {
                Text(
                    stringResource(R.string.objects_not_found, search.trim()),
                    Modifier.padding(horizontal = 16.dp, vertical = 24.dp),
                )
            }
        }
        sections(list, current, actions)
    }
}

private fun LazyListScope.sections(
    list: ObjectList.Loaded,
    current: ObjectEntry?,
    actions: ObjectsActions,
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
        ObjectItem(entry, isCurrent = entry == current, onOpen = { actions.onOpen(entry) })
    }
}

@Composable
private fun ObjectItem(
    entry: ObjectEntry,
    isCurrent: Boolean,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var isMenuOpen by remember { mutableStateOf(false) }
    val copier = rememberCopier()
    val table = entry.parentTable
    ListItem(
        selected = isCurrent,
        onClick = onOpen,
        modifier = modifier.onSecondaryClick { isMenuOpen = true },
        leadingContent = { Icon(painterResource(entry.kind.icon), contentDescription = null) },
        trailingContent = {
            Box {
                BarButton(
                    R.drawable.ic_more_vert,
                    stringResource(R.string.objects_options, entry.name),
                    onClick = { isMenuOpen = true },
                )
                DropdownMenu(expanded = isMenuOpen, onDismissRequest = { isMenuOpen = false }) {
                    val close = { isMenuOpen = false }
                    MenuAction(stringResource(R.string.objects_open), close, onOpen)
                    MenuAction(stringResource(R.string.grid_copy_name), close) { copier.copyText(entry.name) }
                }
            }
        },
        supportingContent =
            table?.let { { Text(stringResource(R.string.objects_on_table, it), maxLines = 1) } },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { isMenuOpen = true },
        onLongClickLabel = stringResource(R.string.grid_more),
    ) { Text(entry.name, maxLines = 2, overflow = TextOverflow.Ellipsis) }
}
