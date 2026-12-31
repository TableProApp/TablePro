package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.EditLock
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.ffi.RowEstimate
import app.tablepro.ffi.RunEvent
import app.tablepro.ffi.TableStructure
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableEditor
import app.tablepro.interop.TablePage
import app.tablepro.interop.TableProException
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSort
import app.tablepro.model.session.SessionStore
import app.tablepro.model.session.reconnectIfLost
import app.tablepro.model.session.whenBack
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** A page that has been read. It stays until the next one can take its place. */
public class ShownPage internal constructor(
    public val view: PageView,
    public val grid: GridModel,
    /** For the page of one of its rows, see [RowSources]. */
    public val sourceId: String,
    internal val source: RowSource,
    internal val page: TablePage,
) : AutoCloseable {
    /** False when the engine reaches a page only through those before it. */
    public val canSeek: Boolean = page.canSeek

    /** Why no row of it can be changed. Null when they can. */
    public var lock: EditLock? = null
        internal set

    override fun close() {
        grid.close()
        source.close()
    }
}

public sealed interface RowCount {
    public data object Unknown : RowCount

    public data object Counting : RowCount

    /** What the server keeps for its own planning. */
    public data class About(
        public val rows: Long,
    ) : RowCount

    public data class Exactly(
        public val rows: Long,
    ) : RowCount
}

public data class TableUiState(
    /** The page asked for, which [page] becomes. */
    public val view: PageView,
    public val page: ShownPage? = null,
    public val isReading: Boolean = true,
    /** Why the last read failed. The page before it stays. */
    public val error: TableProException? = null,
    /** The page was cut at this many rows, for they are too large to hold. */
    public val cutAt: Long? = null,
    public val rowCount: RowCount = RowCount.Unknown,
    /** The delete under way. */
    public val delete: SaveStep? = null,
) {
    /** Whether rows may follow the page on the screen. */
    public val hasNext: Boolean
        get() {
            val page = page ?: return false
            val rows = page.grid.uiState.value.rowCount
            val end = page.view.offset + rows
            return if (rowCount is RowCount.Exactly) end < rowCount.rows else rows >= page.view.size || cutAt != null
        }
}

public sealed interface StructureState {
    public data object Loading : StructureState

    public data class Loaded(
        public val structure: TableStructure,
    ) : StructureState

    public data class Failed(
        public val error: TableProException,
    ) : StructureState
}

/** The rows of one table, a page at a time, and what the table is made of. */
@HiltViewModel(assistedFactory = TableViewModel.Factory::class)
public class TableViewModel
    @AssistedInject
    constructor(
        @Assisted private val address: TableAddress,
        @Assisted private val kind: ObjectKindTag,
        /** To look for a row that was just added, where the key goes up. */
        @Assisted private val newestFirst: Boolean,
        private val savedState: SavedStateHandle,
        private val sessions: SessionStore<DatabaseSession>,
        private val sources: RowSources,
        private val changes: TableChanges,
        saves: RowSaves,
    ) : ViewModel() {
        private val hold = sessions.hold(address.connectionId, address.database)
        private val mutableUiState = MutableStateFlow(TableUiState(savedState.view()))
        public val uiState: StateFlow<TableUiState> = mutableUiState.asStateFlow()

        private val mutableStructure = MutableStateFlow<StructureState>(StructureState.Loading)
        public val structure: StateFlow<StructureState> = mutableStructure.asStateFlow()

        private val wanted = MutableStateFlow(Wanted(savedState.view()))
        private val save = checkNotNull(saves.of(address))
        private var deleting: Deleting? = null
        private var preparing: Job? = null
        private var counting: Job? = null
        private var describing: Job? = null

        init {
            onWorkEnd {
                deleting?.close()
                uiState.value.page?.close()
                hold.close()
            }
            viewModelScope.launch { wanted.collectLatest(::read) }
            viewModelScope.launch { changes.of(address).collect { refresh() } }
            viewModelScope.launch {
                sessions.whenBack(address.connectionId, address.database) {
                    if (uiState.value.error != null) refresh()
                    if (mutableStructure.value is StructureState.Failed) describe()
                }
            }
        }

        /** Sorting begins at the first row, since the page is of other rows then. */
        public fun sort(sort: GridSort?): Unit = open(uiState.value.view.copy(offset = 0, sort = sort))

        public fun resize(size: Int): Unit =
            open(uiState.value.view.let { it.copy(offset = it.offset / size * size, size = size) })

        /** [number] counts from 1. */
        public fun goToPage(number: Long): Unit =
            open(uiState.value.view.let { it.copy(offset = (number.coerceAtLeast(1) - 1) * it.size) })

        public fun next(): Unit = open(uiState.value.view.let { it.copy(offset = it.offset + it.size) })

        public fun previous(): Unit =
            open(uiState.value.view.let { it.copy(offset = (it.offset - it.size).coerceAtLeast(0)) })

        /** Reads the page again, and what the table is made of. */
        public fun refresh() {
            wanted.update { it.copy(refresh = true, revision = it.revision + 1) }
            if (describing != null) describe()
        }

        public fun retry() {
            sessions.reconnectIfLost(address.connectionId, address.database)
            refresh()
        }

        public fun dismissError(): Unit = mutableUiState.update { it.copy(error = null) }

        /** Counts every row on the server. */
        public fun count() {
            counting?.cancel()
            counting =
                viewModelScope.launch {
                    val before = uiState.value.rowCount
                    mutableUiState.update { it.copy(rowCount = RowCount.Counting) }
                    try {
                        val rows = session().rowCount(address.table)
                        mutableUiState.update { it.copy(rowCount = RowCount.Exactly(rows)) }
                    } catch (error: TableProException) {
                        mutableUiState.update { it.copy(rowCount = before, error = error) }
                    }
                }
        }

        /** Reads the structure for whoever looks at it. */
        public fun describe() {
            describing?.cancel()
            describing =
                viewModelScope.launch {
                    if (mutableStructure.value is StructureState.Failed) mutableStructure.value = StructureState.Loading
                    mutableStructure.value =
                        try {
                            StructureState.Loaded(session().structure(address.table, kind))
                        } catch (error: TableProException) {
                            StructureState.Failed(error)
                        }
                }
        }

        /** Asks about deleting the rows picked in the grid. */
        public fun askToDelete() {
            val page = uiState.value.page ?: return
            val places =
                page.grid.selection.value.rows
                    .map(Int::toLong)
            if (places.isEmpty() || uiState.value.delete is SaveStep.Saving || !page.source.retain()) return
            deleting?.close()
            deleting = Deleting(page, places)
            delete(isConfirmed = false)
        }

        public fun confirmDelete(): Unit = delete(isConfirmed = true)

        /** Stops a delete under way, which still says whether the rows are gone. */
        public fun stopDelete() {
            // Once it is sent, the rows may be gone, and only the answer says so.
            if (!save.stop()) preparing?.cancel()
        }

        public fun dismissDelete(): Unit = endDelete(null)

        private fun delete(isConfirmed: Boolean) {
            val deleting = deleting ?: return
            if (uiState.value.delete is SaveStep.Saving) return
            if (isConfirmed) mutableUiState.update { it.copy(delete = SaveStep.Saving) }
            val job =
                viewModelScope.launch {
                    try {
                        val rows = deleting.page.source.rows
                        session().openTableEditor(address.table).use { editor ->
                            editor.deleteRows(rows, deleting.places)
                            if (isConfirmed) {
                                endDelete(deleted(save.save(editor, rows), deleting.page))
                            } else {
                                val question = editor.question()
                                mutableUiState.update { it.copy(delete = question) }
                            }
                        }
                    } catch (error: TableProException) {
                        endDelete(error.beforeSaving())
                    }
                }
            preparing = job
            // Stopped before anything was sent.
            job.invokeOnCompletion { cause -> if (cause != null) endDelete(null) }
        }

        private fun endDelete(step: SaveStep?) {
            deleting?.close()
            deleting = null
            mutableUiState.update { it.copy(delete = step) }
        }

        private fun deleted(
            result: RowSave.Result,
            page: ShownPage,
        ): SaveStep? =
            when (result) {
                is RowSave.Result.Stopped -> {
                    result.step
                }

                RowSave.Result.NotSent -> {
                    null
                }

                RowSave.Result.Saved -> {
                    page.grid.select { it.clear() }
                    null
                }
            }

        private suspend fun session() = sessions.connect(address.connectionId, address.database)

        private fun open(view: PageView) {
            savedState[OFFSET] = view.offset
            savedState[SIZE] = view.size
            savedState[SORT_COLUMN] = view.sort?.column
            savedState[SORT_ASCENDING] = view.sort?.ascending
            wanted.update { Wanted(view, revision = it.revision + 1) }
        }

        private suspend fun read(wanted: Wanted) {
            val before = uiState.value.page
            val lastCount = counting
            mutableUiState.update { it.copy(view = wanted.view, isReading = true, error = null) }
            try {
                val session = session()
                session.openTableEditor(address.table, wanted.refresh).use { editor ->
                    val view =
                        if (newestFirst &&
                            SORT_COLUMN !in savedState
                        ) {
                            wanted.view.newestFirst(editor)
                        } else {
                            wanted.view
                        }
                    if (view != wanted.view) mutableUiState.update { it.copy(view = view) }
                    val page =
                        session.readTablePage(
                            address.table,
                            view.size,
                            view.offset,
                            view.columnSort,
                            after = before?.takeIf { it.isBefore(view) }?.page,
                        )
                    show(page, view, editor)
                }
                if (before == null || wanted.refresh) estimate(session, lastCount)
            } catch (error: TableProException) {
                mutableUiState.update { it.copy(isReading = false, error = error) }
            }
        }

        /** Whether [next] can go on from this page, which an engine that cannot seek needs. */
        private fun ShownPage.isBefore(next: PageView) =
            !canSeek && !uiState.value.isReading && next == view.copy(offset = view.offset + view.size)

        /** Puts the page on the screen with its first rows, and stays until it has the last. */
        private suspend fun show(
            page: TablePage,
            view: PageView,
            editor: TableEditor,
        ) {
            var next: ShownPage? = null
            var isShown = false
            var cutAt: Long? = null
            try {
                page.run.events.collect { event ->
                    when (event) {
                        is RunEvent.ResultSetStarted -> next = page.toShown(view, editor)
                        is RunEvent.ColumnsResolved, is RunEvent.RowsAppended -> next?.grid?.refresh()
                        is RunEvent.ByteLimitReached -> cutAt = event.retained.toLong()
                        is RunEvent.Finished -> event.outcome.error()?.let { throw it }
                        else -> return@collect
                    }
                    val ready = next
                    if (ready != null && !isShown && event is RunEvent.RowsAppended) {
                        ready.grid.uiState.first { it.isLoaded }
                        isShown = true
                        replace(ready, editor)
                    }
                }
                val ready = checkNotNull(next) { "a table page has one result set" }
                ready.grid.refresh()
                ready.grid.uiState.first { it.isFinished }
                if (!isShown) {
                    isShown = true
                    replace(ready, editor)
                }
                mutableUiState.update {
                    it.copy(isReading = false, cutAt = cutAt, rowCount = ready.countAtEnd(cutAt) ?: it.rowCount)
                }
            } finally {
                page.run.cancel()
                if (!isShown) next?.close() ?: page.close()
            }
        }

        private fun TablePage.toShown(
            view: PageView,
            editor: TableEditor,
        ): ShownPage? {
            val rows = run.resultSet(0) ?: return null
            val keyColumn = editor.columns.indexOfFirst { it.primaryKey }.takeIf { it >= 0 }
            val source = RowSource(rows, visibleColumns, onClose = ::close)
            val grid = GridModel(rows, visibleColumns, viewModelScope, keyColumn)
            return ShownPage(view, grid, sources.add(source), source, this)
        }

        private suspend fun replace(
            next: ShownPage,
            editor: TableEditor,
        ) {
            next.lock = editor.lock(next.source.rows)
            val before = uiState.value.page
            mutableUiState.update { it.copy(page = next, cutAt = null) }
            before?.close()
        }

        private suspend fun estimate(
            session: DatabaseSession,
            lastCount: Job?,
        ) {
            val estimate = session.rowEstimate(address.table)
            // A count that was asked for during this read knows better.
            if (counting !== lastCount) return
            mutableUiState.update {
                val isAtEnd = it.page?.countAtEnd(it.cutAt) != null
                it.copy(rowCount = if (isAtEnd) it.rowCount else estimate.toCount(it.rowCount))
            }
        }

        @AssistedFactory
        public interface Factory {
            public fun create(
                address: TableAddress,
                kind: ObjectKindTag,
                newestFirst: Boolean,
            ): TableViewModel
        }

        private data class Wanted(
            val view: PageView,
            val refresh: Boolean = false,
            val revision: Int = 0,
        )

        /** The picked rows of [page], which stay as they were picked when the table is read again behind the question. */
        private class Deleting(
            val page: ShownPage,
            val places: List<Long>,
        ) : AutoCloseable {
            override fun close(): Unit = page.source.close()
        }
    }

/** Unchanged where the table has no key of one column. */
private fun PageView.newestFirst(editor: TableEditor): PageView {
    val key = editor.columns.withIndex().singleOrNull { it.value.primaryKey } ?: return this
    return if (sort == null) copy(sort = GridSort(key.index, ascending = false)) else this
}

/** A page that is not full is the last one, so the rows are counted. */
private fun ShownPage.countAtEnd(cutAt: Long?): RowCount? {
    val rows = grid.uiState.value.rowCount
    val isLast = rows < view.size && cutAt == null && (rows > 0 || view.offset == 0L)
    return if (isLast) RowCount.Exactly(view.offset + rows) else null
}

/** An earlier count may no longer hold after the rows changed, so it is only about right. */
private fun RowEstimate.toCount(before: RowCount): RowCount =
    when (this) {
        is RowEstimate.Exact -> RowCount.Exactly(rows.toLong())
        is RowEstimate.Approximate -> RowCount.About(rows.toLong())
        RowEstimate.Unknown -> if (before is RowCount.Exactly) RowCount.About(before.rows) else before
    }

private fun SavedStateHandle.view(): PageView {
    val sort = get<Int>(SORT_COLUMN)?.let { GridSort(it, get<Boolean>(SORT_ASCENDING) == true) }
    return PageView(get<Long>(OFFSET) ?: 0, get<Int>(SIZE) ?: PageView().size, sort)
}

private const val OFFSET = "offset"
private const val SIZE = "size"
private const val SORT_COLUMN = "sort_column"
private const val SORT_ASCENDING = "sort_ascending"
