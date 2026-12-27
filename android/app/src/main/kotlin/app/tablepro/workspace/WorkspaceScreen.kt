package app.tablepro.workspace

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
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
    onBack: () -> Unit,
    viewModel: WorkspaceViewModel,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    WorkspaceScreen(uiState, onBack, onConnect = viewModel::connect, onReconnect = viewModel::reconnect)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun WorkspaceScreen(
    uiState: WorkspaceUiState,
    onBack: () -> Unit,
    onConnect: () -> Unit,
    onReconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var current by rememberSaveable { mutableStateOf(WorkspaceSection.Objects) }
    NavigationSuiteScaffold(
        modifier = modifier,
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
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(uiState.name.orEmpty(), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    navigationIcon = {
                        IconButton(onClick = onBack) {
                            Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
                        }
                    },
                )
            },
        ) { insets ->
            val content = Modifier.padding(insets)
            when (val status = uiState.status) {
                WorkspaceStatus.Connecting -> {
                    LoadingPlaceholder(stringResource(R.string.workspace_connecting), content)
                }

                is WorkspaceStatus.Failed -> {
                    ErrorPlaceholder(
                        stringResource(R.string.workspace_connect_failed),
                        status.error,
                        onConnect,
                        content,
                    )
                }

                WorkspaceStatus.Disconnected -> {
                    Placeholder(
                        icon = R.drawable.ic_database,
                        title = stringResource(R.string.workspace_disconnected),
                        modifier = content,
                        actionLabel = stringResource(R.string.workspace_connect),
                        onAction = onConnect,
                    )
                }

                is WorkspaceStatus.Connected -> {
                    Column(content) {
                        HealthNotice(status.health, onReconnect)
                        Section(current)
                    }
                }
            }
        }
    }
}

/** What was loaded stays readable while the core reconnects, so this sits above it. */
@Composable
private fun HealthNotice(
    health: SessionHealthTag,
    onReconnect: () -> Unit,
) {
    val message =
        when (health) {
            SessionHealthTag.Online -> return
            is SessionHealthTag.Reconnecting -> R.string.workspace_reconnecting
            SessionHealthTag.Offline -> R.string.workspace_offline
            is SessionHealthTag.Failed -> R.string.workspace_lost
        }
    ListItem(
        trailingContent = {
            if (health is SessionHealthTag.Failed) {
                TextButton(onClick = onReconnect) { Text(stringResource(R.string.workspace_reconnect)) }
            }
        },
    ) {
        Text(stringResource(message))
    }
}

/** Where the object browser, the query editor and the history go. Each takes its own view model on the session. */
@Composable
private fun Section(section: WorkspaceSection) {
    Placeholder(
        icon = section.icon,
        title = stringResource(section.label),
        body = stringResource(R.string.workspace_not_built),
    )
}
