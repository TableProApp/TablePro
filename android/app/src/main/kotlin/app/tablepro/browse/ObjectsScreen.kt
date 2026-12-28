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
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.rememberIsLate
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
        Column(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets).imePadding()) {
            PlaceChips(uiState, choosing, onChoose = { choosing = it }, actions, Modifier.padding(sides.sides()))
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
                        Objects(uiState, list, current, actions, sides.withRoomForButton())
                    }
                }
            }
        }
    }
}

/** Where the list is from, for an engine that has more than one place. */
@Composable
private fun PlaceChips(
    uiState: ObjectsUiState,
    choosing: PlaceKind?,
    onChoose: (PlaceKind?) -> Unit,
    actions: ObjectsActions,
    modifier: Modifier = Modifier,
) {
    if (uiState.databases == null && uiState.schemas == null) return
    FlowRow(modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        uiState.databases?.let { places ->
            PlaceChip(places, R.string.objects_database, R.string.objects_database_is, onChoose, PlaceKind.Database) {
                if (choosing == PlaceKind.Database) {
                    val title = stringResource(R.string.objects_choose_database)
                    PlaceSheet(title, places, actions.onOpenDatabase, onClose = { onChoose(null) })
                }
            }
        }
        uiState.schemas?.let { places ->
            PlaceChip(places, R.string.objects_schema, R.string.objects_schema_is, onChoose, PlaceKind.Schema) {
                if (choosing == PlaceKind.Schema) {
                    val title = stringResource(R.string.objects_choose_schema)
                    PlaceSheet(title, places, actions.onOpenSchema, onClose = { onChoose(null) })
                }
            }
        }
    }
}

/** [sheet] opens at the chip. */
@Composable
private fun PlaceChip(
    places: Places,
    @StringRes none: Int,
    @StringRes some: Int,
    onChoose: (PlaceKind) -> Unit,
    kind: PlaceKind,
    sheet: @Composable () -> Unit,
) {
    val name = places.current
    val label = if (name == null) stringResource(none) else stringResource(some, name)
    Box {
        AssistChip(
            onClick = { onChoose(kind) },
            label = {
                Text(
                    name ?: label,
                    Modifier.semantics { contentDescription = label },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            trailingIcon = { Icon(painterResource(R.drawable.ic_arrow_drop_down), contentDescription = null) },
        )
        sheet()
    }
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
    uiState: ObjectsUiState,
    list: ObjectList.Loaded,
    current: ObjectEntry?,
    actions: ObjectsActions,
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
                uiState.search,
                actions.onSearch,
                stringResource(if (hasKeys) R.string.objects_search_keys else R.string.objects_search),
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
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
                    stringResource(R.string.objects_not_found, uiState.search.trim()),
                    Modifier.padding(horizontal = 16.dp, vertical = 24.dp),
                )
            }
        }
        sections(list, current, actions)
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
        val keyKind = section.keyKinds?.let { stringResource(it[index].label) }
        ObjectItem(entry, isCurrent = entry == current, keyKind, onOpen = { actions.onOpen(entry) })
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
    var isMenuOpen by remember { mutableStateOf(false) }
    val copier = rememberCopier()
    val details = keyKind ?: entry.parentTable?.let { stringResource(R.string.objects_on_table, it) }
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
            details?.let { { Text(it, maxLines = 1) } },
        verticalAlignment = Alignment.CenterVertically,
        onLongClick = { isMenuOpen = true },
        onLongClickLabel = stringResource(R.string.grid_more),
    ) { Text(entry.name, maxLines = 2, overflow = TextOverflow.Ellipsis) }
}
