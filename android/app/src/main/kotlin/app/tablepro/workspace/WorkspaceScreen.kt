package app.tablepro.workspace

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteItem
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldValue.Hidden
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldValue.Visible
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.material3.adaptive.navigationsuite.rememberNavigationSuiteScaffoldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import app.tablepro.R
import app.tablepro.browse.Exit
import app.tablepro.browse.ObjectsActions
import app.tablepro.browse.UnsavedChangesDialog
import app.tablepro.browse.rememberUnsavedChanges
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.isWideWindow
import app.tablepro.interop.Environment
import app.tablepro.model.browse.ObjectsViewModel
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.workspace.DisconnectViewModel
import app.tablepro.model.workspace.WorkspaceStatus
import app.tablepro.model.workspace.WorkspaceUiState
import app.tablepro.model.workspace.WorkspaceViewModel
import app.tablepro.navigation.ObjectList
import app.tablepro.navigation.close
import app.tablepro.navigation.openFrom
import app.tablepro.navigation.rememberPanes
import app.tablepro.workspace.bar.WorkspaceBarActions

enum class WorkspaceSection(
    @StringRes val label: Int,
    @DrawableRes val icon: Int,
) {
    Objects(R.string.workspace_objects, R.drawable.ic_objects),
    Queries(R.string.workspace_queries, R.drawable.ic_queries),
    History(R.string.workspace_history, R.drawable.ic_history),
}

@Composable
fun WorkspaceScreen(
    connectionId: String,
    onBack: () -> Unit,
    onEdit: () -> Unit,
    viewModel: WorkspaceViewModel,
    objects: ObjectsViewModel,
    disconnecting: DisconnectViewModel,
) {
    var current by rememberSaveable { mutableStateOf(WorkspaceSection.Objects) }
    val isChoosing = rememberSaveable { mutableStateOf(false) }
    val uiState = viewModel.uiState.collectAsStateWithLifecycle()
    val objectsState = objects.uiState.collectAsStateWithLifecycle()
    val pages = rememberNavBackStack(ObjectList)
    val unsaved =
        rememberUnsavedChanges { exit ->
            when (exit) {
                Exit.Form -> Unit
                Exit.Workspace -> onBack()
                Exit.Disconnect -> disconnecting.disconnect()
                is Exit.Open -> pages.openFrom(exit.from, exit.page)
                is Exit.Close -> pages.close(exit.page)
            }
        }
    val on =
        remember(viewModel, objects, disconnecting, unsaved) {
            WorkspaceBarActions(
                onChoose = { isChoosing.value = it },
                onOpenDatabase = objects::openDatabase,
                onOpenSchema = objects::openSchema,
                onShowInfo = viewModel::showInfo,
                onCloseInfo = viewModel::closeInfo,
                onDisconnect = { unsaved.leave(Exit.Disconnect) },
            )
        }
    val onObjects =
        remember(objects) {
            ObjectsActions(
                onSearch = objects::search,
                onRefresh = objects::refresh,
                onRetry = objects::retry,
                onDismissError = objects::dismissError,
            )
        }
    val lists = WorkspaceSection.entries.associateWith { rememberLazyListState() }
    val shared =
        remember(connectionId, on, onObjects) {
            SharedWorkspace(connectionId, unsaved, on, onObjects, lists, uiState, objectsState, isChoosing)
        }
    WorkspaceScreen(
        uiState = uiState.value,
        sections = rememberSections(shared, pages, onShow = { current = it }),
        current = current,
        onSelect = { current = it },
        onBack = onBack,
        onConnect = viewModel::connect,
        onReconnect = viewModel::reconnect,
        onForgetHostKey = viewModel::forgetHostKey,
        onEdit = onEdit,
    )
    UnsavedChangesDialog(unsaved)
    val question by disconnecting.question.collectAsStateWithLifecycle()
    DisconnectDialog(
        uiState.value.connection
            ?.name
            .orEmpty(),
        question,
        DisconnectActions(
            onDisconnect = disconnecting::disconnectNow,
            onEnd = disconnecting::endTransactions,
            onDismiss = disconnecting::dismiss,
        ),
    )
    val isDone by disconnecting.isDone.collectAsStateWithLifecycle()
    val currentOnBack by rememberUpdatedState(onBack)
    if (isDone) LaunchedEffect(Unit) { currentOnBack() }
}

@Composable
internal fun WorkspaceScreen(
    uiState: WorkspaceUiState,
    sections: Sections,
    current: WorkspaceSection,
    onSelect: (WorkspaceSection) -> Unit,
    onBack: () -> Unit,
    onConnect: () -> Unit,
    onReconnect: () -> Unit,
    onForgetHostKey: () -> Unit,
    onEdit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val shown = sections.pages.getValue(current)
    val status = uiState.status
    val isConnected = status is WorkspaceStatus.Connected
    val hasRail = isWideWindow()
    val suite = suiteType(hasRail)
    // A page needs the room the bar takes. The rail takes none it needs.
    val hasBar = hasRail || shown.entries.size == 1 || !isConnected
    val bar = rememberNavigationSuiteScaffoldState(if (hasBar) Visible else Hidden)
    LaunchedEffect(bar, hasBar) { if (hasBar) bar.show() else bar.hide() }

    // The button floats over the notice below a page too, which has buttons of its own.
    var noticeHeight by remember { mutableStateOf(0.dp) }
    NavigationSuiteScaffold(
        modifier = modifier.onPreviewKeyEvent { isConnected && it.isNewQuery && true.also { sections.onNewQuery() } },
        navigationSuiteType = suite,
        state = bar,
        primaryActionContent = {
            if (hasBar && isConnected) {
                NewQueryButton(
                    sections.lists.getValue(current),
                    sections.onNewQuery,
                    Modifier.padding(bottom = if (hasRail) 0.dp else noticeHeight),
                )
            }
        },
        navigationItems = {
            WorkspaceSection.entries.forEach { section ->
                NavigationSuiteItem(
                    selected = section == current,
                    onClick = { onSelect(section) },
                    icon = { Icon(painterResource(section.icon), contentDescription = null) },
                    label = { Text(stringResource(section.label)) },
                    // Material keeps a hidden bar in the page, where the Tab key would pass it.
                    modifier = Modifier.focusProperties { canFocus = hasBar },
                    navigationSuiteType = suite,
                )
            }
        },
    ) {
        if (status is WorkspaceStatus.Connected) {
            Connected(shown, current, onSelect) {
                val density = LocalDensity.current
                Box(Modifier.onSizeChanged { noticeHeight = with(density) { it.height.toDp() } }) {
                    HealthNotice(status.health, onReconnect, onForgetHostKey)
                }
            }
        } else {
            NotOpen(uiState.connection, onBack) {
                ConnectStatus(status, onConnect, onForgetHostKey, onEdit, it)
            }
        }
    }
}

@Composable
private fun Connected(
    shown: SectionPages,
    current: WorkspaceSection,
    onSelect: (WorkspaceSection) -> Unit,
    notice: @Composable () -> Unit,
) {
    BackHandler(enabled = current != WorkspaceSection.Objects) { onSelect(WorkspaceSection.Objects) }
    val hasResults = current == WorkspaceSection.Queries && shown.entries.size > EDITOR_DEPTH
    Column {
        NavDisplay(
            entries = shown.entries,
            // A page keeps clear of the edges it is at, and with a notice below it that is not the bottom one.
            modifier = Modifier.weight(1f),
            sceneStrategies = listOf(rememberPanes(stacks = hasResults)),
            onBack = shown.onBack,
        )
        // Below the page, so it comes and goes without moving what somebody is about to tap.
        notice()
    }
}

/** The list of queries and the editor. What is open on top of them came out of a run. */
private const val EDITOR_DEPTH = 2

/** Left alone Material puts a bar under a phone on its side, where the height is what is short. */
@Composable
private fun suiteType(hasRail: Boolean) =
    if (hasRail) {
        NavigationSuiteType.WideNavigationRailCollapsed
    } else {
        NavigationSuiteScaffoldDefaults.navigationSuiteType(currentWindowAdaptiveInfoV2())
    }

/** Over [list] it says what it does, until something is scrolled out from under it. */
@Composable
private fun NewQueryButton(
    list: LazyListState,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val label = stringResource(R.string.query_new)
    val icon = @Composable { Icon(painterResource(R.drawable.ic_add), label) }
    if (isWideWindow()) {
        // A rail does not center it over the sections by itself.
        FloatingActionButton(onClick, modifier.padding(start = 20.dp), content = icon)
        return
    }
    val isAtTop by remember(list) { derivedStateOf { list.firstVisibleItemIndex == 0 } }
    // The button hides its text from a screen reader, since it comes and goes.
    ExtendedFloatingActionButton(text = { Text(label) }, icon, onClick, modifier, isAtTop)
}

private val KeyEvent.isNewQuery get() = type == KeyEventType.KeyDown && isCtrlPressed && key == Key.N

/** The connection is not there yet, or no more, so there is no section to show. */
@Composable
private fun NotOpen(
    connection: ConnectionItem?,
    onBack: () -> Unit,
    content: @Composable (Modifier) -> Unit,
) = Scaffold(
    topBar = {
        PageBar(
            title = connection?.name.orEmpty(),
            place = Place(environment = connection?.environment ?: Environment.None),
            detail = connection?.address.orEmpty(),
            onBack = onBack,
        )
    },
) { insets -> content(Modifier.padding(insets)) }
