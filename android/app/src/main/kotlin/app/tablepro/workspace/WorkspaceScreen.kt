package app.tablepro.workspace

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.ui.NavDisplay
import app.tablepro.R
import app.tablepro.browse.ObjectsActions
import app.tablepro.browse.UnsavedChangesDialog
import app.tablepro.browse.rememberUnsavedChanges
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.isWideWindow
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.Environment
import app.tablepro.model.browse.ObjectsViewModel
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.workspace.DisconnectViewModel
import app.tablepro.model.workspace.WorkspaceStatus
import app.tablepro.model.workspace.WorkspaceUiState
import app.tablepro.model.workspace.WorkspaceViewModel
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
    val unsaved = rememberUnsavedChanges()
    val on =
        remember(viewModel, objects, disconnecting, unsaved) {
            WorkspaceBarActions(
                onChoose = { isChoosing.value = it },
                onOpenDatabase = objects::openDatabase,
                onOpenSchema = objects::openSchema,
                onShowInfo = viewModel::showInfo,
                onCloseInfo = viewModel::closeInfo,
                onDisconnect = { unsaved.leave(disconnecting::disconnect) },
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
    val shared =
        remember(connectionId, on, onObjects) {
            SharedWorkspace(connectionId, unsaved, on, onObjects, uiState, objectsState, isChoosing)
        }
    WorkspaceScreen(
        uiState = uiState.value,
        sections = rememberSections(shared, onLeave = onBack, onShow = { current = it }),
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

    NavigationSuiteScaffold(
        modifier = modifier.onPreviewKeyEvent { isConnected && it.isNewQuery && true.also { sections.onNewQuery() } },
        navigationSuiteType = suite,
        state = bar,
        primaryActionContent = { if (hasBar && isConnected) NewQueryButton(sections.onNewQuery) },
        navigationItems = {
            WorkspaceSection.entries.forEach { section ->
                NavigationSuiteItem(
                    selected = section == current,
                    onClick = { onSelect(section) },
                    icon = { Icon(painterResource(section.icon), contentDescription = null) },
                    label = { Text(stringResource(section.label)) },
                    navigationSuiteType = suite,
                )
            }
        },
    ) {
        if (status is WorkspaceStatus.Connected) {
            Connected(status, shown, current, onSelect, onReconnect, onForgetHostKey)
        } else {
            NotOpen(uiState.connection, onBack) {
                ConnectStatus(status, onConnect, onForgetHostKey, onEdit, it)
            }
        }
    }
}

@Composable
private fun Connected(
    status: WorkspaceStatus.Connected,
    shown: SectionPages,
    current: WorkspaceSection,
    onSelect: (WorkspaceSection) -> Unit,
    onReconnect: () -> Unit,
    onForgetHostKey: () -> Unit,
) {
    BackHandler(enabled = current != WorkspaceSection.Objects) { onSelect(WorkspaceSection.Objects) }
    Column {
        val isHealthy = status.health == SessionHealthTag.Online
        HealthNotice(status.health, onReconnect, onForgetHostKey, Modifier.windowInsetsPadding(noticeInsets()))
        NavDisplay(
            entries = shown.entries,
            modifier = if (isHealthy) Modifier else Modifier.consumeWindowInsets(WindowInsets.statusBars),
            sceneStrategies = listOf(rememberPanes()),
            onBack = shown.onBack,
        )
    }
}

/** Left alone Material puts a bar under a phone on its side, where the height is what is short. */
@Composable
private fun suiteType(hasRail: Boolean) =
    if (hasRail) {
        NavigationSuiteType.WideNavigationRailCollapsed
    } else {
        NavigationSuiteScaffoldDefaults.navigationSuiteType(currentWindowAdaptiveInfoV2())
    }

@Composable
private fun NewQueryButton(onClick: () -> Unit) =
    // A rail does not center it over the sections by itself.
    FloatingActionButton(onClick, if (isWideWindow()) Modifier.padding(start = 20.dp) else Modifier) {
        Icon(painterResource(R.drawable.ic_add), stringResource(R.string.query_new))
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

@Composable
private fun noticeInsets() = WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)
