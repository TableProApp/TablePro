package app.tablepro.connections

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.Placeholder
import app.tablepro.common.scrollingContent
import app.tablepro.interop.Environment
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.theme.label

/** One connection beside the list. [onBack] is null while the list is in sight. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectionDetailsScreen(
    connection: ConnectionItem,
    commands: ConnectionCommands,
    onBack: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    var isMenuOpen by remember { mutableStateOf(false) }
    Scaffold(
        modifier = modifier,
        topBar = {
            TopAppBar(
                title = {},
                navigationIcon = {
                    if (onBack != null) {
                        IconButton(onClick = onBack) {
                            Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
                        }
                    }
                },
                actions = {
                    Box {
                        IconButton(onClick = { isMenuOpen = true }) {
                            Icon(painterResource(R.drawable.ic_more_vert), stringResource(R.string.more_options))
                        }
                        ConnectionMenu(connection, commands, isMenuOpen, { isMenuOpen = false })
                    }
                },
            )
        },
    ) { insets ->
        Column(
            Modifier.scrollingContent(insets).padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Column(
                Modifier.padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
                horizontalAlignment = Alignment.Start,
            ) {
                EngineIcon(connection.engineId, connection.color, size = 64.dp)
                Text(
                    connection.name,
                    Modifier.semantics { heading() },
                    style = MaterialTheme.typography.headlineMedium,
                )
                if (connection.environment != Environment.None) EnvironmentLabel(connection.environment)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { commands.open(connection) }) { Text(stringResource(R.string.connection_open)) }
                    FilledTonalButton(onClick = { commands.edit(connection) }) {
                        Text(stringResource(R.string.connection_edit))
                    }
                }
            }
            Facts(connection)
        }
    }
}

@Composable
private fun Facts(connection: ConnectionItem) {
    Column {
        if (connection.isFile) {
            Fact(
                stringResource(R.string.section_file),
                connection.address,
                note = stringResource(R.string.details_file_note),
            )
        } else {
            Fact(stringResource(R.string.section_server), "${connection.engine}\n${connection.address}")
            Fact(stringResource(R.string.field_database), connection.database)
            Fact(stringResource(R.string.field_username), connection.username)
            Fact(stringResource(R.string.details_ssh), connection.sshHost.orEmpty())
        }
        if (connection.isReadOnly) {
            Fact(stringResource(R.string.safe_mode), stringResource(R.string.safe_mode_read_only))
        }
        connection.color?.let { Fact(stringResource(R.string.color), stringResource(it.label)) }
    }
}

/** Nothing at all for an empty [value]: a default is not a fact about the connection. */
@Composable
private fun Fact(
    label: String,
    value: String,
    note: String? = null,
) {
    if (value.isEmpty()) return
    ListItem(
        overlineContent = { Text(label) },
        supportingContent = note?.let { { Text(it) } },
    ) { Text(value) }
}

/** Fills the pane until a connection is chosen. */
@Composable
fun NoConnectionChosen(modifier: Modifier = Modifier) {
    Placeholder(
        icon = R.drawable.ic_database,
        title = stringResource(R.string.connections_choose),
        modifier = modifier,
    )
}
