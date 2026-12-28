package app.tablepro.connections

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.annotation.StringRes
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.Messages
import app.tablepro.common.errorDetails
import app.tablepro.model.connections.CommandOutcome
import app.tablepro.model.connections.ConnectionCommand
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.connections.ConnectionsUiState
import app.tablepro.model.connections.ConnectionsViewModel

/** What people can do with a connection, from the list, its menu or the pane beside it. */
class ConnectionCommands(
    val open: (ConnectionItem) -> Unit,
    val edit: (ConnectionItem) -> Unit,
    val duplicate: (ConnectionItem) -> Unit,
    val delete: (List<ConnectionItem>) -> Unit,
    val saveCopy: (ConnectionItem) -> Unit,
    val saveBack: (ConnectionItem) -> Unit,
    val canSaveBack: suspend (ConnectionItem) -> Boolean,
)

/** The commands of one window, with the questions they ask first and what they say after. */
@Composable
fun rememberConnectionCommands(
    messages: Messages,
    onOpen: (ConnectionItem) -> Unit,
    onEdit: (ConnectionItem) -> Unit,
    onReadFile: (connectionId: String) -> Unit,
    viewModel: ConnectionsViewModel = hiltViewModel(),
): ConnectionCommands {
    val resources = LocalResources.current
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val connections = (uiState as? ConnectionsUiState.Loaded)?.connections.orEmpty()
    // Ids, because a turned phone or a killed process brings back only what fits in saved state.
    var deleting by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var savingBack by rememberSaveable { mutableStateOf<String?>(null) }
    var copying by rememberSaveable { mutableStateOf<Pair<String, String>?>(null) }

    val saveCopy =
        rememberLauncherForActivityResult(CreateDocument(DATABASE_TYPE)) { uri ->
            val (id, name) = copying ?: return@rememberLauncherForActivityResult
            if (uri == null) return@rememberLauncherForActivityResult
            onReadFile(id)
            viewModel.saveCopy(id, name, uri.toString())
        }

    val deleted = connections.filter { it.id in deleting }
    if (deleted.isNotEmpty()) {
        DeleteDialog(
            deleted,
            onDelete = {
                deleting = emptyList()
                viewModel.delete(deleted)
            },
            onDismiss = { deleting = emptyList() },
        )
    }
    connections.find { it.id == savingBack }?.let { connection ->
        SaveBackDialog(
            title = R.string.save_back_title,
            body = stringResource(R.string.save_back_body, connection.name),
            onReplace = {
                savingBack = null
                onReadFile(connection.id)
                viewModel.saveBack(connection)
            },
            onDismiss = { savingBack = null },
        )
    }
    val outcome by viewModel.outcome.collectAsStateWithLifecycle()
    CommandResult(
        outcome,
        messages,
        onShow = viewModel::outcomeShown,
        onReplace = { viewModel.saveBack(it, replaceChanged = true) },
    )

    return remember(viewModel, onOpen, onEdit) {
        ConnectionCommands(
            open = onOpen,
            edit = onEdit,
            duplicate = { viewModel.duplicate(it, resources.getString(R.string.connection_copy_name, it.name)) },
            delete = { items -> deleting = items.map(ConnectionItem::id) },
            saveCopy = {
                copying = it.id to it.name
                saveCopy.launch(it.address)
            },
            saveBack = { savingBack = it.id },
            canSaveBack = viewModel::canSaveBack,
        )
    }
}

@Composable
private fun Said(
    text: String,
    messages: Messages,
    onShow: () -> Unit,
) {
    val currentOnShow by rememberUpdatedState(onShow)
    LaunchedEffect(text) {
        messages.show(text)
        currentOnShow()
    }
}

@Composable
internal fun CommandResult(
    result: CommandOutcome?,
    messages: Messages,
    onShow: () -> Unit,
    onReplace: (ConnectionItem) -> Unit,
) {
    when (result) {
        null -> {}

        is CommandOutcome.Duplicated -> {
            Said(stringResource(R.string.connection_saved, result.name), messages, onShow)
        }

        is CommandOutcome.CopySaved -> {
            Said(stringResource(R.string.copy_saved, result.name), messages, onShow)
        }

        is CommandOutcome.SavedBack -> {
            Said(stringResource(R.string.saved_back, result.name), messages, onShow)
        }

        is CommandOutcome.OriginalChanged -> {
            SaveBackDialog(
                title = R.string.original_changed_title,
                body = stringResource(R.string.original_changed_body, result.connection.name),
                onReplace = {
                    onShow()
                    onReplace(result.connection)
                },
                onDismiss = onShow,
            )
        }

        is CommandOutcome.Failed -> {
            AlertDialog(
                onDismissRequest = onShow,
                icon = { Icon(painterResource(R.drawable.ic_error), contentDescription = null) },
                title = { Text(stringResource(result.command.failure, result.name)) },
                text = {
                    val hint = R.string.save_back_instead.takeIf { result.command == ConnectionCommand.SaveBack }
                    val text = listOfNotNull(errorDetails(result.cause), hint?.let { stringResource(it) })
                    Text(text.joinToString("\n\n"), Modifier.verticalScroll(rememberScrollState()))
                },
                confirmButton = {
                    TextButton(onClick = onShow) { Text(stringResource(R.string.close)) }
                },
            )
        }
    }
}

private val ConnectionCommand.failure: Int
    @StringRes get() =
        when (this) {
            ConnectionCommand.Duplicate -> R.string.duplicate_failed
            ConnectionCommand.Delete -> R.string.delete_connection_failed
            ConnectionCommand.SaveCopy -> R.string.save_copy_failed
            ConnectionCommand.SaveBack -> R.string.save_back_failed
        }

@Composable
private fun DeleteDialog(
    connections: List<ConnectionItem>,
    onDelete: () -> Unit,
    onDismiss: () -> Unit,
) {
    val count = connections.size
    val body =
        if (connections.any {
                it.isFile
            }
        ) {
            R.plurals.delete_connections_file_body
        } else {
            R.plurals.delete_connections_body
        }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(painterResource(R.drawable.ic_delete), contentDescription = null) },
        title = {
            Text(
                if (count == 1) {
                    stringResource(R.string.delete_connection_title, connections.single().name)
                } else {
                    pluralStringResource(R.plurals.delete_connections_title, count, count)
                },
            )
        },
        text = { Text(pluralStringResource(body, count), Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = {
            TextButton(onClick = onDelete) {
                Text(pluralStringResource(R.plurals.delete_connections_action, count, count))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun SaveBackDialog(
    @StringRes title: Int,
    body: String,
    onReplace: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(painterResource(R.drawable.ic_file_save), contentDescription = null) },
        title = { Text(stringResource(title)) },
        text = { Text(body, Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = { TextButton(onClick = onReplace) { Text(stringResource(R.string.save_back_action)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

/** Every command on [connection]. [onSelect] starts a selection with it, in a list. */
@Composable
fun ConnectionMenu(
    connection: ConnectionItem,
    commands: ConnectionCommands,
    expanded: Boolean,
    onDismiss: () -> Unit,
    onSelect: (() -> Unit)? = null,
) {
    val canSaveBack by produceState(false, connection, expanded) {
        value = expanded && commands.canSaveBack(connection)
    }

    fun choosing(command: () -> Unit): () -> Unit =
        {
            onDismiss()
            command()
        }
    DropdownMenu(expanded, onDismissRequest = onDismiss) {
        if (onSelect != null) {
            MenuItem(R.string.connection_open, R.drawable.ic_file_open, choosing { commands.open(connection) })
        }
        MenuItem(R.string.connection_edit, R.drawable.ic_edit, choosing { commands.edit(connection) })
        MenuItem(R.string.connection_duplicate, R.drawable.ic_content_copy, choosing { commands.duplicate(connection) })
        if (onSelect != null) MenuItem(R.string.connection_select, R.drawable.ic_check, choosing(onSelect))
        if (connection.isFile) {
            HorizontalDivider()
            MenuItem(R.string.connection_save_copy, R.drawable.ic_save_as, choosing { commands.saveCopy(connection) })
            MenuItem(
                R.string.connection_save_back,
                R.drawable.ic_file_save,
                choosing { commands.saveBack(connection) },
                enabled = canSaveBack,
            )
        }
        HorizontalDivider()
        MenuItem(R.string.connection_delete, R.drawable.ic_delete, choosing { commands.delete(listOf(connection)) })
    }
}

@Composable
private fun MenuItem(
    @StringRes label: Int,
    icon: Int,
    onClick: () -> Unit,
    enabled: Boolean = true,
) {
    DropdownMenuItem(
        text = { Text(stringResource(label)) },
        onClick = onClick,
        leadingIcon = { Icon(painterResource(icon), contentDescription = null) },
        enabled = enabled,
    )
}

// The type SQLite's makers registered. An app without it would name the copy after another type.
private const val DATABASE_TYPE = "application/vnd.sqlite3"
