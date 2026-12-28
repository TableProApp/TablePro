package app.tablepro.workspace

import androidx.compose.foundation.layout.imePadding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.navigation3.runtime.EntryProviderScope
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavKey
import app.tablepro.R
import app.tablepro.browse.DefinitionScreen
import app.tablepro.browse.KeyScreen
import app.tablepro.browse.ObjectsScreen
import app.tablepro.browse.RowScreen
import app.tablepro.browse.TableScreen
import app.tablepro.browse.hasRows
import app.tablepro.browse.rememberUnsavedChanges
import app.tablepro.common.Placeholder
import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.browse.DefinitionViewModel
import app.tablepro.model.browse.KeyViewModel
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.RowViewModel
import app.tablepro.model.browse.TableViewModel
import app.tablepro.navigation.Definition
import app.tablepro.navigation.ObjectList
import app.tablepro.navigation.Panes
import app.tablepro.navigation.Row
import app.tablepro.navigation.StoredKey
import app.tablepro.navigation.Table
import app.tablepro.navigation.TableLook
import app.tablepro.navigation.closeAfter
import app.tablepro.navigation.hasPaneBeside
import app.tablepro.navigation.isListShown
import app.tablepro.navigation.leaveAll
import app.tablepro.navigation.openFrom

/** The Objects section: its list, and what is opened from it. */
internal class ObjectPages(
    private val shared: SharedWorkspace,
    private val backStack: NavBackStack<NavKey>,
    private val onLeave: () -> Unit,
) {
    private val panes = Panes(WorkspaceSection.Objects)
    private val connectionId = shared.connectionId
    private val unsaved = shared.unsaved

    fun entries(scope: EntryProviderScope<NavKey>): Unit =
        with(scope) {
            entry<ObjectList>(metadata = panes.list { NothingOpen() }) { Objects() }
            entry<Table>(metadata = panes.detail()) { TablePage(it) }
            entry<TableLook>(metadata = panes.detail()) { LookPage(it) }
            entry<Definition>(metadata = panes.detail()) { DefinitionPage(it) }
            entry<StoredKey>(metadata = panes.detail()) { KeyPage(it) }
            entry<Row>(metadata = panes.extra()) { RowPage(it) }
        }

    @Composable
    private fun Objects() =
        ObjectsScreen(
            bar = shared.bar,
            on = shared.on,
            uiState = shared.objects,
            actions = shared.onObjects,
            onBack = { unsaved.leave(onLeave) },
            onOpen = { open(ObjectList, it.page(shared.objects.sessionDatabase)) },
            current = backStack.getOrNull(1)?.takeIf { hasPaneBeside() }?.entry(),
            list = shared.lists.getValue(WorkspaceSection.Objects),
        )

    @Composable
    private fun TablePage(table: Table) =
        TableScreen(
            name = table.name,
            place = shared.place(table.database, table.schema),
            onBack = leaving(table),
            onOpenRow = { sourceId, view, place -> open(table, Row(table, sourceId, view, place)) },
            viewModel =
                hiltViewModel<TableViewModel, TableViewModel.Factory> {
                    it.create(table.address(connectionId), table.kind, newestFirst = false)
                },
            layouts = hiltViewModel(),
        )

    /** What is typed in the form it was opened from stays, so nothing here has to ask. */
    @Composable
    private fun LookPage(look: TableLook) =
        TableScreen(
            name = look.table.name,
            place = shared.place(look.table.database, look.table.schema),
            onBack = { backStack.leaveAll(look) },
            onOpenRow = { sourceId, view, place ->
                backStack.openFrom(look, Row(table = null, sourceId, view, place))
            },
            viewModel =
                hiltViewModel<TableViewModel, TableViewModel.Factory> {
                    it.create(look.table.address(connectionId), look.table.kind, newestFirst = true)
                },
            layouts = hiltViewModel(),
            isLook = true,
        )

    @Composable
    private fun DefinitionPage(definition: Definition) =
        DefinitionScreen(
            name = definition.name,
            place = shared.place(definition.database, definition.schema),
            onBack = leaving(definition),
            viewModel =
                hiltViewModel<DefinitionViewModel, DefinitionViewModel.Factory> {
                    it.create(connectionId, definition.database, definition.entry())
                },
        )

    @Composable
    private fun KeyPage(key: StoredKey) =
        KeyScreen(
            name = key.key,
            place = shared.place(key.database, schema = null),
            onBack = leaving(key),
            onOpenRow = { sourceId, place -> open(key, Row(table = null, sourceId, PageView(), place)) },
            viewModel =
                hiltViewModel<KeyViewModel, KeyViewModel.Factory> {
                    it.create(connectionId, key.database, key.key)
                },
            layouts = hiltViewModel(),
        )

    @Composable
    private fun RowPage(row: Row) =
        RowScreen(
            tableName = row.table?.name.orEmpty(),
            place = shared.place(row.table?.database, row.table?.schema),
            // Nothing can be typed in a row that is only looked at, and the form it was opened from has its own say.
            unsaved = if (row.table == null) rememberUnsavedChanges() else unsaved,
            isBeside = hasPaneBeside(),
            onClose = { backStack.leaveAll(row) },
            viewModel =
                hiltViewModel<RowViewModel, RowViewModel.Factory> { it.create(row.address(connectionId)) },
            onLook = { row.table?.let { backStack.openFrom(row, TableLook(it)) } },
        )

    @Composable
    private fun NothingOpen() =
        Placeholder(
            icon = R.drawable.ic_objects,
            title = stringResource(R.string.objects_none_open),
            modifier = Modifier.imePadding(),
        )

    private fun open(
        from: NavKey,
        screen: NavKey,
    ) = unsaved.leave { backStack.openFrom(from, screen) }

    /** Beside its list, a page has nowhere to go back to. With a row beside it, back closes the row first. */
    @Composable
    private fun leaving(page: NavKey): (() -> Unit)? {
        if (isListShown()) return null
        return {
            unsaved.leave { if (backStack.last() == page) backStack.leaveAll(page) else backStack.closeAfter(page) }
        }
    }
}

private fun ObjectEntry.page(database: String?): NavKey =
    when {
        kind.hasRows -> Table(database, schema, name, kind)
        kind == ObjectKindTag.KEY -> StoredKey(database, name)
        else -> Definition(database, schema, name, kind, parentTable)
    }

private fun NavKey.entry(): ObjectEntry? =
    when (this) {
        is Table -> ObjectEntry(schema, name, kind, parentTable = null)
        is Definition -> entry()
        is StoredKey -> ObjectEntry(schema = null, key, ObjectKindTag.KEY, parentTable = null)
        else -> null
    }
