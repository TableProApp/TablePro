package app.tablepro.navigation

import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import app.tablepro.R
import app.tablepro.common.isWideWindow
import app.tablepro.common.rememberMessages
import app.tablepro.connections.ConnectionDetailsScreen
import app.tablepro.connections.ConnectionsScreen
import app.tablepro.connections.NoConnectionChosen
import app.tablepro.connections.form.ConnectionFormScreen
import app.tablepro.connections.form.NewConnectionScreen
import app.tablepro.connections.rememberConnectionCommands
import app.tablepro.model.browse.ObjectsViewModel
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.connections.ConnectionsUiState
import app.tablepro.model.connections.ConnectionsViewModel
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.model.connections.form.ConnectionFormViewModel
import app.tablepro.model.connections.form.FormTarget
import app.tablepro.model.session.WindowViewModel
import app.tablepro.model.workspace.DisconnectViewModel
import app.tablepro.model.workspace.WorkspaceViewModel
import app.tablepro.prompts.PromptDialog
import app.tablepro.workspace.WorkspaceScreen

/** One window's screens. The back stack comes back after the process is killed, and each workspace connects again. */
@Composable
fun TableProNavigation(
    modifier: Modifier = Modifier,
    window: WindowViewModel = hiltViewModel(),
    connections: ConnectionsViewModel = hiltViewModel(),
) {
    val backStack = rememberNavBackStack(Connections)
    val messages = rememberMessages()
    val resources = LocalResources.current
    val library by connections.uiState.collectAsStateWithLifecycle()
    val panes = remember { Panes(Connections) }
    val showsBoth = isWideWindow()
    val command by connections.command.collectAsStateWithLifecycle()
    val question by window.question.collectAsStateWithLifecycle()

    fun open(connectionId: String) {
        messages.clear()
        backStack.open(Workspace(connectionId))
    }

    fun showDetails(connectionId: String) {
        backStack.removeAll { it is ConnectionDetails }
        backStack.open(ConnectionDetails(connectionId))
    }

    val commands =
        rememberConnectionCommands(
            messages = messages,
            onOpen = remember(backStack) { { connection -> open(connection.id) } },
            onEdit =
                remember(backStack) { { connection -> backStack.open(ConnectionForm(connectionId = connection.id)) } },
            // Saving a copy opens the file, and an encrypted one asks for its key.
            onReadFile = window::showQuestionsOf,
        )

    fun showSaved(
        form: ConnectionForm,
        saved: ConnectionFormUiState.Saved,
    ) {
        backStack.leave(form)
        backStack.leave(NewConnection)
        if (showsBoth && backStack.last() !is Workspace) showDetails(saved.connectionId)
        val text = if (saved.isOpen) R.string.connection_saved_open else R.string.connection_saved
        val action =
            when {
                saved.isOpen -> R.string.workspace_reconnect
                saved.isNew -> R.string.open
                else -> null
            }
        messages.show(resources.getString(text, saved.name), action?.let(resources::getString)) {
            if (saved.isOpen) window.reopen(saved.connectionId) else open(saved.connectionId)
        }
    }

    // Shows between the panes, where no screen draws.
    Surface(modifier) {
        NavDisplay(
            backStack = backStack,
            sceneStrategies = listOf(rememberPanes(isAlone = library.isEmpty)),
            entryDecorators =
                listOf(
                    rememberSaveableStateHolderNavEntryDecorator(),
                    rememberViewModelStoreNavEntryDecorator(),
                ),
            entryProvider =
                entryProvider {
                    entry<Connections>(metadata = panes.list { NoConnectionChosen() }) {
                        ConnectionsScreen(
                            uiState = library,
                            commands = commands,
                            onChoose = { if (showsBoth) showDetails(it.id) else commands.open(it) },
                            onNew = { backStack.open(NewConnection) },
                            onSearch = connections::search,
                            onToggle = connections::toggleSelected,
                            onClearSelection = connections::clearSelection,
                            onRetry = connections::retry,
                            snackbars = messages.host,
                            running = command,
                            current =
                                backStack
                                    .filterIsInstance<ConnectionDetails>()
                                    .lastOrNull()
                                    ?.connectionId
                                    ?.takeIf { showsBoth },
                        )
                    }
                    entry<ConnectionDetails>(metadata = panes.detail()) { key ->
                        val connection = library.find(key.connectionId)
                        if (connection != null) {
                            ConnectionDetailsScreen(
                                connection,
                                commands,
                                onBack = { backStack.leave(key) }.takeUnless { showsBoth },
                            )
                        } else if (library is ConnectionsUiState.Loaded) {
                            // It was deleted, here or in another window.
                            LaunchedEffect(key) { backStack.leave(key) }
                        }
                    }
                    entry<NewConnection> { key ->
                        NewConnectionScreen(
                            onBack = { backStack.leave(key) },
                            onChoose = { backStack.open(ConnectionForm(engineId = it)) },
                        )
                    }
                    entry<ConnectionForm> { key ->
                        ConnectionFormScreen(
                            onClose = { backStack.leave(key) },
                            // Who gave up a new connection is done with choosing its engine too.
                            onDiscard = {
                                backStack.leave(key)
                                backStack.leave(NewConnection)
                            },
                            onSave = { showSaved(key, it) },
                            onConnect = window::showQuestionsOf,
                            viewModel =
                                hiltViewModel<ConnectionFormViewModel, ConnectionFormViewModel.Factory> {
                                    it.create(key.target)
                                },
                        )
                    }
                    entry<Workspace> { key ->
                        LaunchedEffect(key) { window.hold(key.connectionId) }
                        WorkspaceScreen(
                            connectionId = key.connectionId,
                            onBack = { backStack.leave(key) },
                            onEdit = { backStack.open(ConnectionForm(connectionId = key.connectionId)) },
                            viewModel =
                                hiltViewModel<WorkspaceViewModel, WorkspaceViewModel.Factory> {
                                    it.create(key.connectionId)
                                },
                            objects =
                                hiltViewModel<ObjectsViewModel, ObjectsViewModel.Factory> {
                                    it.create(key.connectionId)
                                },
                            disconnecting =
                                hiltViewModel<DisconnectViewModel, DisconnectViewModel.Factory> {
                                    it.create(key.connectionId)
                                },
                        )
                    }
                },
        )
    }
    question?.let { PromptDialog(it) }
}

private fun ConnectionsUiState.find(connectionId: String): ConnectionItem? =
    (this as? ConnectionsUiState.Loaded)?.connections?.find { it.id == connectionId }

private val ConnectionsUiState.isEmpty: Boolean
    get() = (this as? ConnectionsUiState.Loaded)?.connections?.isEmpty() == true

private val ConnectionForm.target: FormTarget
    get() = connectionId?.let(FormTarget::Edit) ?: FormTarget.New(engineId.orEmpty())
