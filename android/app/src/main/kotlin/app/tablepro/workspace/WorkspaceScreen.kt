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
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldValue.Hidden
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldValue.Visible
import androidx.compose.material3.adaptive.navigationsuite.rememberNavigationSuiteScaffoldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.ui.NavDisplay
import androidx.window.core.layout.WindowSizeClass
import app.tablepro.R
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.model.workspace.WorkspaceStatus
import app.tablepro.model.workspace.WorkspaceUiState
import app.tablepro.model.workspace.WorkspaceViewModel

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
    viewModel: WorkspaceViewModel,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    WorkspaceScreen(
        uiState = uiState,
        sections = rememberSections(connectionId, uiState.name.orEmpty(), onBack),
        onBack = onBack,
        onConnect = viewModel::connect,
        onReconnect = viewModel::reconnect,
    )
}

@Composable
internal fun WorkspaceScreen(
    uiState: WorkspaceUiState,
    sections: Map<WorkspaceSection, SectionPages>,
    onBack: () -> Unit,
    onConnect: () -> Unit,
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var current by rememberSaveable { mutableStateOf(WorkspaceSection.Objects) }
    val shown = sections.getValue(current)
    val window = currentWindowAdaptiveInfoV2().windowSizeClass
    // Material puts the sections in a bar when the window is low, such as a phone on its side.
    val isRail =
        window.isAtLeastBreakpoint(
            WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND,
            WindowSizeClass.HEIGHT_DP_MEDIUM_LOWER_BOUND,
        )
    // A page needs the room the bar takes. The rail takes none it needs.
    val hasBar = isRail || shown.entries.size == 1 || uiState.status !is WorkspaceStatus.Connected
    val bar = rememberNavigationSuiteScaffoldState(if (hasBar) Visible else Hidden)
    LaunchedEffect(bar, hasBar) { if (hasBar) bar.show() else bar.hide() }

    NavigationSuiteScaffold(
        modifier = modifier,
        state = bar,
        navigationSuiteItems = {
            WorkspaceSection.entries.forEach { section ->
                item(
                    selected = section == current,
                    onClick = { current = section },
                    icon = { Icon(painterResource(section.icon), contentDescription = null) },
                    label = { Text(stringResource(section.label)) },
                )
            }
        },
    ) {
        when (val status = uiState.status) {
            WorkspaceStatus.Connecting -> {
                NotOpen(uiState.name, onBack) { LoadingPlaceholder(stringResource(R.string.workspace_connecting), it) }
            }

            is WorkspaceStatus.Failed -> {
                NotOpen(uiState.name, onBack) {
                    ErrorPlaceholder(stringResource(R.string.workspace_connect_failed), status.error, onConnect, it)
                }
            }

            WorkspaceStatus.Disconnected -> {
                NotOpen(uiState.name, onBack) {
                    Placeholder(
                        icon = R.drawable.ic_database,
                        title = stringResource(R.string.workspace_disconnected),
                        modifier = it,
                        actionLabel = stringResource(R.string.workspace_connect),
                        onAction = onConnect,
                    )
                }
            }

            is WorkspaceStatus.Connected -> {
                // The other sections are one step from Objects, and Objects is one step from the connections.
                BackHandler(enabled = current != WorkspaceSection.Objects) { current = WorkspaceSection.Objects }
                Column {
                    val isHealthy = status.health == SessionHealthTag.Online
                    HealthNotice(status.health, onReconnect, Modifier.windowInsetsPadding(noticeInsets()))
                    NavDisplay(
                        entries = shown.entries,
                        modifier = if (isHealthy) Modifier else Modifier.consumeWindowInsets(WindowInsets.statusBars),
                        sceneStrategies = listOf(rememberPanes()),
                        onBack = shown.onBack,
                    )
                }
            }
        }
    }
}

/** The connection is not there yet, or no more, so there is no section to show. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun NotOpen(
    name: String?,
    onBack: () -> Unit,
    content: @Composable (Modifier) -> Unit,
) = Scaffold(
    topBar = {
        TopAppBar(
            title = { Text(name.orEmpty(), maxLines = 1, overflow = TextOverflow.Ellipsis) },
            navigationIcon = {
                IconButton(onClick = onBack) {
                    Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
                }
            },
        )
    },
) { insets -> content(Modifier.padding(insets)) }

@Composable
private fun noticeInsets() = WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)

/** What was loaded stays readable while the core reconnects, so this sits above it. */
@Composable
private fun HealthNotice(
    health: SessionHealthTag,
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val message =
        when (health) {
            SessionHealthTag.Online -> return
            is SessionHealthTag.Reconnecting -> R.string.workspace_reconnecting
            SessionHealthTag.Offline -> R.string.workspace_offline
            is SessionHealthTag.Failed -> R.string.workspace_lost
        }
    ListItem(
        modifier = modifier,
        trailingContent = {
            if (health is SessionHealthTag.Failed) {
                TextButton(onClick = onReconnect) { Text(stringResource(R.string.workspace_reconnect)) }
            }
        },
    ) {
        Text(stringResource(message))
    }
}
