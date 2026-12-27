package app.tablepro.workspace

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.common.errorWords
import app.tablepro.common.text
import app.tablepro.ffi.HostKeyFailure
import app.tablepro.ffi.NetworkAddress
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.TableProException
import app.tablepro.model.workspace.WorkspaceStatus
import app.tablepro.network.rememberLocalNetworkAccess
import app.tablepro.prompts.Fingerprint

/** Shows [content] while the connection is open, and what to do about it while it is not. */
@Composable
fun ConnectStatus(
    status: WorkspaceStatus,
    onConnect: () -> Unit,
    onReconnect: () -> Unit,
    onForgetHostKey: () -> Unit,
    onEdit: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    when (status) {
        WorkspaceStatus.Connecting -> {
            LoadingPlaceholder(stringResource(R.string.workspace_connecting), modifier)
        }

        is WorkspaceStatus.Failed -> {
            ConnectFailure(status.error, onConnect, onForgetHostKey, onEdit, modifier)
        }

        WorkspaceStatus.Disconnected -> {
            Placeholder(
                icon = R.drawable.ic_database,
                title = stringResource(R.string.workspace_disconnected),
                modifier = modifier,
                actionLabel = stringResource(R.string.workspace_connect),
                onAction = onConnect,
            )
        }

        is WorkspaceStatus.Connected -> {
            Column(modifier) {
                HealthNotice(status.health, onReconnect, onForgetHostKey)
                content()
            }
        }
    }
}

@Composable
private fun ConnectFailure(
    error: TableProException,
    onConnect: () -> Unit,
    onForgetHostKey: () -> Unit,
    onEdit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val blocked = error.info.blocked
    val hostKey = error.info.hostKey
    when {
        blocked != null -> {
            LocalNetworkBlocked(blocked, onConnect, modifier)
        }

        hostKey != null -> {
            HostKeyChanged(hostKey, onForgetHostKey, modifier)
        }

        else -> {
            ErrorPlaceholder(stringResource(R.string.workspace_connect_failed), error, onConnect, modifier) {
                TextButton(onClick = onEdit) { Text(stringResource(R.string.connection_edit)) }
            }
        }
    }
}

@Composable
private fun LocalNetworkBlocked(
    address: NetworkAddress,
    onConnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val access = rememberLocalNetworkAccess(onAllow = onConnect)
    val body = if (access.opensSettings) R.string.local_network_settings_body else R.string.local_network_body
    val action = if (access.opensSettings) R.string.local_network_open_settings else R.string.local_network_allow
    Placeholder(
        icon = R.drawable.ic_lan,
        title = stringResource(R.string.local_network_title),
        modifier = modifier,
        body = stringResource(body, address.text),
        actionLabel = stringResource(action),
        onAction = access.request,
    )
}

/** Someone may be between this device and the server, so going on takes a decision and is not the main button. */
@Composable
private fun HostKeyChanged(
    failure: HostKeyFailure,
    onForgetHostKey: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Placeholder(
        icon = R.drawable.ic_gpp_bad,
        title = stringResource(R.string.host_key_changed_title),
        modifier = modifier,
        body = stringResource(R.string.host_key_changed_body, failure.host),
    ) {
        Fingerprint(failure.algorithm, failure.fingerprint)
        if (failure.trustAllowed) {
            TextButton(onClick = onForgetHostKey) { Text(stringResource(R.string.host_key_accept)) }
        }
    }
}

/** What was loaded stays readable while the core reconnects, so this sits above it. */
@Composable
private fun HealthNotice(
    health: SessionHealthTag,
    onReconnect: () -> Unit,
    onForgetHostKey: () -> Unit,
) {
    val message =
        when (health) {
            SessionHealthTag.Online -> return
            is SessionHealthTag.Reconnecting -> R.string.workspace_reconnecting
            SessionHealthTag.Offline -> R.string.workspace_offline
            is SessionHealthTag.Failed -> R.string.workspace_lost
        }
    val reason = (health as? SessionHealthTag.Failed)?.reason
    val acceptsHostKey = reason?.hostKey?.trustAllowed == true
    ListItem(
        supportingContent = reason?.let { { Text(errorWords(it)) } },
        trailingContent = {
            when {
                acceptsHostKey -> {
                    TextButton(onClick = onForgetHostKey) { Text(stringResource(R.string.host_key_accept)) }
                }

                health is SessionHealthTag.Failed -> {
                    TextButton(onClick = onReconnect) { Text(stringResource(R.string.workspace_reconnect)) }
                }
            }
        },
    ) {
        Text(stringResource(message))
    }
}
