package app.tablepro.workspace

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.recalculateWindowInsets
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.runtime.NavEntryDecorator
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberDecoratedNavEntries
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import app.tablepro.R
import app.tablepro.browse.UnsavedChangesDialog
import app.tablepro.browse.rememberUnsavedChanges
import app.tablepro.common.Placeholder
import app.tablepro.navigation.HistoryList
import app.tablepro.navigation.ObjectList
import app.tablepro.navigation.QueryList
import app.tablepro.navigation.leave

/** The pages open in one section, the list first. */
internal class SectionPages(
    val entries: List<NavEntry<NavKey>>,
    val onBack: () -> Unit,
)

/** Each section keeps its pages while another one is on the screen. */
@Composable
internal fun rememberSections(
    connectionId: String,
    connectionName: String,
    onLeave: () -> Unit,
): Map<WorkspaceSection, SectionPages> {
    val name = rememberUpdatedState(connectionName)
    val unsaved = rememberUnsavedChanges()
    UnsavedChangesDialog(unsaved)

    val objects = rememberNavBackStack(ObjectList)
    val queries = rememberNavBackStack(QueryList)
    val history = rememberNavBackStack(HistoryList)
    val objectPages = ObjectPages(connectionId, name, objects, unsaved, onLeave)
    return mapOf(
        WorkspaceSection.Objects to
            rememberPages(objects, entryProvider { objectPages.entries(this) }),
        WorkspaceSection.Queries to
            rememberPages(queries, entryProvider { entry<QueryList> { NotBuilt(WorkspaceSection.Queries) } }),
        WorkspaceSection.History to
            rememberPages(history, entryProvider { entry<HistoryList> { NotBuilt(WorkspaceSection.History) } }),
    )
}

@Composable
private fun rememberPages(
    backStack: NavBackStack<NavKey>,
    entryProvider: (NavKey) -> NavEntry<NavKey>,
): SectionPages {
    val entries =
        rememberDecoratedNavEntries(
            backStack,
            listOf(
                rememberSaveableStateHolderNavEntryDecorator(),
                rememberViewModelStoreNavEntryDecorator(),
                remember { paneInsets() },
            ),
            entryProvider,
        )
    return SectionPages(entries) { backStack.leave(backStack.last()) }
}

/** A page beside another one keeps clear only of the window's edges it is at. */
private fun paneInsets() =
    NavEntryDecorator<NavKey> { entry ->
        // Without a fixed size, recalculateWindowInsets does nothing.
        Box(Modifier.fillMaxSize().recalculateWindowInsets()) { entry.Content() }
    }

/** Where the query editor and the history go. */
@Composable
private fun NotBuilt(section: WorkspaceSection) =
    Placeholder(
        icon = section.icon,
        title = stringResource(section.label),
        body = stringResource(R.string.workspace_not_built),
    )
