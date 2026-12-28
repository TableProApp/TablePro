package app.tablepro.workspace

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.recalculateWindowInsets
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.EntryProviderScope
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.runtime.NavEntryDecorator
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberDecoratedNavEntries
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import app.tablepro.browse.UnsavedChangesDialog
import app.tablepro.browse.rememberUnsavedChanges
import app.tablepro.history.HistoryScreen
import app.tablepro.model.history.HistoryViewModel
import app.tablepro.navigation.HistoryList
import app.tablepro.navigation.ObjectList
import app.tablepro.navigation.QueryList
import app.tablepro.navigation.leave
import java.util.UUID

/** The pages open in one section, the list first. */
internal class SectionPages(
    val entries: List<NavEntry<NavKey>>,
    val onBack: () -> Unit,
)

/** What the workspace shows, and the ways from one section into another. */
internal class Sections(
    val pages: Map<WorkspaceSection, SectionPages>,
    val onNewQuery: () -> Unit,
)

/** Each section keeps its pages while another one is on the screen. */
@Composable
internal fun rememberSections(
    shared: SharedWorkspace,
    onLeave: () -> Unit,
    onShow: (WorkspaceSection) -> Unit,
): Sections {
    val objects = rememberNavBackStack(ObjectList)
    val queries = rememberNavBackStack(QueryList)
    val history = rememberNavBackStack(HistoryList)
    val objectPages = ObjectPages(shared, objects, onLeave)
    // The other sections are one step from Objects, and Objects is one step from the connections.
    val toObjects = { onShow(WorkspaceSection.Objects) }
    val queryPages = QueryPages(shared, queries, toObjects)

    // A query is only ever open in Queries, so there is one text field for one draft.
    fun showQuery(id: String) {
        queryPages.open(id)
        onShow(WorkspaceSection.Queries)
    }
    val pages =
        mapOf(
            WorkspaceSection.Objects to
                rememberPages(objects, entryProvider { objectPages.entries(this) }),
            WorkspaceSection.Queries to
                rememberPages(queries, entryProvider { queryPages.entries(this) }),
            WorkspaceSection.History to
                rememberPages(history, entryProvider { historyEntry(shared, toObjects, ::showQuery) }),
        )
    return Sections(pages, onNewQuery = { showQuery(UUID.randomUUID().toString()) })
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

private fun EntryProviderScope<NavKey>.historyEntry(
    shared: SharedWorkspace,
    onBack: () -> Unit,
    onOpenQuery: (id: String) -> Unit,
) = entry<HistoryList> {
    HistoryScreen(
        bar = shared.bar,
        on = shared.on,
        onBack = onBack,
        onOpen = onOpenQuery,
        viewModel =
            hiltViewModel<HistoryViewModel, HistoryViewModel.Factory> { it.create(shared.connectionId) },
    )
}

/** A page beside another one keeps clear only of the window's edges it is at. */
private fun paneInsets() =
    NavEntryDecorator<NavKey> { entry ->
        // Without a fixed size, recalculateWindowInsets does nothing.
        Box(Modifier.fillMaxSize().recalculateWindowInsets()) { entry.Content() }
    }
