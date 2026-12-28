package app.tablepro.connections

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.plus
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldColors
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.EnvironmentLabel
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.MoreMenu
import app.tablepro.common.PageBar
import app.tablepro.common.PageItem
import app.tablepro.common.PickedBar
import app.tablepro.common.Placeholder
import app.tablepro.common.SearchField
import app.tablepro.common.onSecondaryClick
import app.tablepro.common.rememberMenuState
import app.tablepro.interop.Environment
import app.tablepro.model.connections.ConnectionCommand
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.connections.ConnectionsUiState
import kotlinx.coroutines.flow.drop

/** [current] is the connection in the pane beside the list. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectionsScreen(
    uiState: ConnectionsUiState,
    commands: ConnectionCommands,
    onChoose: (ConnectionItem) -> Unit,
    onNew: () -> Unit,
    onSearch: (String) -> Unit,
    onToggle: (id: String) -> Unit,
    onClearSelection: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    snackbars: SnackbarHostState = remember { SnackbarHostState() },
    running: ConnectionCommand? = null,
    current: String? = null,
) {
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    val list = rememberLazyListState()
    val isAtTop by remember { derivedStateOf { list.firstVisibleItemIndex == 0 } }
    val loaded = uiState as? ConnectionsUiState.Loaded
    val isSelecting = loaded?.isSelecting == true

    BackHandler(isSelecting, onClearSelection)
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            Column {
                when {
                    loaded != null && isSelecting -> {
                        SelectionBar(loaded, commands, onClearSelection)
                    }

                    loaded != null && loaded.connections.isNotEmpty() -> {
                        ConnectionSearch(loaded.query, onSearch)
                    }

                    else -> {
                        PageBar(stringResource(R.string.connections_title), scrolling = scrolling)
                    }
                }
                if (running != null) {
                    val label = stringResource(R.string.saving_file)
                    LinearProgressIndicator(Modifier.fillMaxWidth().semantics { contentDescription = label })
                }
            }
        },
        floatingActionButton = {
            if (loaded != null && !isSelecting) {
                ExtendedFloatingActionButton(
                    text = { Text(stringResource(R.string.connection_new)) },
                    // The button hides its text from a screen reader, since it comes and goes.
                    icon = { Icon(painterResource(R.drawable.ic_add), stringResource(R.string.connection_new)) },
                    onClick = onNew,
                    expanded = isAtTop,
                )
            }
        },
        snackbarHost = { SnackbarHost(snackbars) },
    ) { insets ->
        when (uiState) {
            ConnectionsUiState.Loading -> {
                LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(insets))
            }

            is ConnectionsUiState.Failed -> {
                ErrorPlaceholder(
                    stringResource(R.string.connections_failed),
                    uiState.error,
                    onRetry,
                    Modifier.padding(insets),
                )
            }

            is ConnectionsUiState.Loaded -> {
                when {
                    uiState.connections.isEmpty() -> {
                        Placeholder(
                            icon = R.drawable.ic_database,
                            title = stringResource(R.string.connections_empty_title),
                            modifier = Modifier.padding(insets),
                            body = stringResource(R.string.connections_empty_body),
                        )
                    }

                    uiState.shown.isEmpty() -> {
                        Placeholder(
                            icon = R.drawable.ic_search,
                            title = stringResource(R.string.nothing_matches, uiState.query.trim()),
                            modifier = Modifier.padding(insets),
                        )
                    }

                    else -> {
                        ConnectionList(uiState, current, commands, onChoose, onToggle, list, insets)
                    }
                }
            }
        }
    }
}

@Composable
private fun SelectionBar(
    uiState: ConnectionsUiState.Loaded,
    commands: ConnectionCommands,
    onClear: () -> Unit,
) {
    val selected = uiState.connections.filter { it.id in uiState.selected }
    PickedBar(pluralStringResource(R.plurals.connections_selected, selected.size, selected.size), onClear) {
        selected.singleOrNull()?.let { connection ->
            BarButton(
                R.drawable.ic_edit,
                stringResource(R.string.connection_edit),
                onClick = {
                    onClear()
                    commands.edit(connection)
                },
            )
            BarButton(
                R.drawable.ic_content_copy,
                stringResource(R.string.connection_duplicate),
                onClick = {
                    onClear()
                    commands.duplicate(connection)
                },
            )
        }
        BarButton(R.drawable.ic_delete, stringResource(R.string.delete), onClick = { commands.delete(selected) })
    }
}

/** In the place of the bar, since the list needs no title. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ConnectionSearch(
    query: String,
    onSearch: (String) -> Unit,
    modifier: Modifier = Modifier,
) = Box(
    modifier
        .fillMaxWidth()
        .windowInsetsPadding(TopAppBarDefaults.windowInsets)
        .padding(horizontal = 16.dp, vertical = 8.dp),
    Alignment.Center,
) {
    SearchField(
        rememberTextFieldState(query),
        stringResource(R.string.connections_search),
        Modifier.widthIn(max = 720.dp).fillMaxWidth(),
        onSearch,
    )
}

@Composable
private fun ConnectionList(
    uiState: ConnectionsUiState.Loaded,
    current: String?,
    commands: ConnectionCommands,
    onChoose: (ConnectionItem) -> Unit,
    onToggle: (id: String) -> Unit,
    state: LazyListState,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    // The floating button must not cover the last row's own button.
    LazyColumn(modifier.fillMaxSize(), state, contentPadding = insets + PaddingValues(bottom = 88.dp)) {
        items(uiState.shown, key = ConnectionItem::id) { connection ->
            ConnectionRow(
                connection = connection,
                isSelecting = uiState.isSelecting,
                isSelected = connection.id in uiState.selected,
                isCurrent = connection.id == current,
                commands = commands,
                onChoose = { onChoose(connection) },
                onToggle = { onToggle(connection.id) },
                modifier = Modifier.animateItem(),
            )
        }
    }
}

@Composable
private fun ConnectionRow(
    connection: ConnectionItem,
    isSelecting: Boolean,
    isSelected: Boolean,
    isCurrent: Boolean,
    commands: ConnectionCommands,
    onChoose: () -> Unit,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (isSelecting) {
        ListItem(
            checked = isSelected,
            onCheckedChange = { onToggle() },
            modifier = modifier,
            supportingContent = { ConnectionSummary(connection) },
            leadingContent = { if (isSelected) SelectedMark() else EngineIcon(connection.engineId, connection.color) },
        ) { ConnectionName(connection) }
        return
    }
    val menu = rememberMenuState()
    PageItem(
        isCurrent = isCurrent,
        onClick = onChoose,
        modifier = modifier.onSecondaryClick { menu.isOpen = true },
        supportingContent = { ConnectionSummary(connection) },
        leadingContent = { EngineIcon(connection.engineId, connection.color) },
        trailingContent = {
            MoreMenu(label = stringResource(R.string.options_for, connection.name), state = menu) { close ->
                ConnectionMenu(connection, commands, close, onToggle)
            }
        },
        onLongClick = onToggle,
        onLongClickLabel = stringResource(R.string.connection_select),
    ) { ConnectionName(connection) }
}

@Composable
private fun ConnectionName(connection: ConnectionItem) {
    Text(connection.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun ConnectionSummary(connection: ConnectionItem) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            stringResource(R.string.connection_engine_and_address, connection.engine, connection.address),
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        if (connection.environment != Environment.None) EnvironmentLabel(connection.environment)
    }
}
