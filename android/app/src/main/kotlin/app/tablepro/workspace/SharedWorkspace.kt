package app.tablepro.workspace

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import app.tablepro.browse.ObjectsActions
import app.tablepro.browse.UnsavedChanges
import app.tablepro.common.Place
import app.tablepro.interop.Environment
import app.tablepro.model.browse.ObjectsUiState
import app.tablepro.model.workspace.WorkspaceUiState
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState

/** What the pages of one workspace have in common: its connection, the place picked in the bar, and the way out. */
@Stable
internal class SharedWorkspace(
    val connectionId: String,
    val unsaved: UnsavedChanges,
    val on: WorkspaceBarActions,
    val onObjects: ObjectsActions,
    /** Where the list of each section is scrolled to. */
    val lists: Map<WorkspaceSection, LazyListState>,
    workspace: State<WorkspaceUiState>,
    objects: State<ObjectsUiState>,
    isChoosing: State<Boolean>,
) {
    private val workspace by workspace
    private val isChoosing by isChoosing
    val objects by objects

    val bar: WorkspaceBarState
        get() = WorkspaceBarState(workspace.connection, objects, isChoosing, workspace.info)

    /** [database] is null for the one the connection was saved with. */
    fun place(
        database: String? = null,
        schema: String? = null,
    ) = Place(
        connection = workspace.connection?.name.orEmpty(),
        environment = workspace.connection?.environment ?: Environment.None,
        database = database ?: objects.savedDatabase,
        schema = schema,
    )
}
