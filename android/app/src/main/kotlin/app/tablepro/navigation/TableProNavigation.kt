package app.tablepro.navigation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import app.tablepro.connections.ConnectionsScreen
import app.tablepro.model.session.WindowViewModel
import app.tablepro.model.workspace.DisconnectViewModel
import app.tablepro.model.workspace.WorkspaceViewModel
import app.tablepro.workspace.WorkspaceScreen

/** One window's screens. The back stack comes back after the process is killed, and each workspace connects again. */
@Composable
fun TableProNavigation(window: WindowViewModel = hiltViewModel()) {
    val backStack = rememberNavBackStack(Connections)
    NavDisplay(
        backStack = backStack,
        entryDecorators =
            listOf(
                rememberSaveableStateHolderNavEntryDecorator(),
                rememberViewModelStoreNavEntryDecorator(),
            ),
        entryProvider =
            entryProvider {
                entry<Connections> {
                    ConnectionsScreen(onOpen = { backStack.open(Workspace(it)) })
                }
                entry<Workspace> { key ->
                    LaunchedEffect(key) { window.hold(key.connectionId) }
                    WorkspaceScreen(
                        connectionId = key.connectionId,
                        onBack = { backStack.leave(key) },
                        viewModel =
                            hiltViewModel<WorkspaceViewModel, WorkspaceViewModel.Factory> {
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
