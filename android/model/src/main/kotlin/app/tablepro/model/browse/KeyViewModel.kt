package app.tablepro.model.browse

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.KeyWindowInfo
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.KeyReader
import app.tablepro.interop.TableProException
import app.tablepro.model.grid.GridModel
import app.tablepro.model.session.SessionStore
import app.tablepro.model.session.reconnectIfLost
import app.tablepro.model.session.whenBack
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

public data class KeyUiState(
    /** What the key is. Null until the first part was read. */
    public val info: KeyWindowInfo? = null,
    /** The value's entries. Null for a type the core does not read. */
    public val grid: GridModel? = null,
    /** For the page of one entry, see [RowSources]. */
    public val sourceId: String? = null,
    public val isReading: Boolean = true,
    public val error: TableProException? = null,
    /** It expired or was deleted. */
    public val isGone: Boolean = false,
)

/** One key of a key-value store, read a part at a time. */
@HiltViewModel(assistedFactory = KeyViewModel.Factory::class)
public class KeyViewModel
    @AssistedInject
    constructor(
        @Assisted("connection") private val connectionId: String,
        @Assisted("database") private val database: String?,
        @Assisted("key") private val key: String,
        private val sessions: SessionStore<DatabaseSession>,
        private val sources: RowSources,
    ) : ViewModel() {
        private val hold = sessions.hold(connectionId, database)
        private val mutableUiState = MutableStateFlow(KeyUiState())
        public val uiState: StateFlow<KeyUiState> = mutableUiState.asStateFlow()

        private val wanted = MutableStateFlow(Wanted())
        private var reader: KeyReader? = null
        private var source: RowSource? = null

        init {
            onWorkEnd {
                uiState.value.grid?.close()
                source?.close()
                reader?.close()
                hold.close()
            }
            viewModelScope.launch { wanted.collectLatest(::read) }
            viewModelScope.launch {
                sessions.whenBack(connectionId, database) { if (uiState.value.error != null) refresh() }
            }
        }

        /** Reads the next part of a long value. */
        public fun readMore(): Unit = wanted.update { Wanted(revision = it.revision + 1) }

        /** Reads the key from its beginning. */
        public fun refresh() {
            sessions.reconnectIfLost(connectionId, database)
            wanted.update { Wanted(startsOver = true, revision = it.revision + 1) }
        }

        private suspend fun read(wanted: Wanted) {
            mutableUiState.update { it.copy(isReading = true, error = null) }
            try {
                val before = reader?.takeUnless { wanted.startsOver }
                val current = before ?: sessions.connect(connectionId, database).openKey(key)
                var isKept = before != null
                try {
                    val info = current.readMore()
                    if (info == null) {
                        mutableUiState.update { it.copy(isReading = false, isGone = true) }
                        return
                    }
                    if (before == null || info.restarted) {
                        isKept = true
                        show(current)
                    } else {
                        uiState.value.grid?.refresh()
                    }
                    mutableUiState.update { it.copy(info = info, isReading = false, isGone = false) }
                } finally {
                    if (!isKept) current.close()
                }
            } catch (error: TableProException) {
                mutableUiState.update { it.copy(isReading = false, error = error) }
            }
        }

        /** The rows of a new reader, or of a key that became one of another type. */
        private suspend fun show(next: KeyReader) {
            val rows = next.openRows()
            val columnCount = rows?.columns()?.size ?: 0
            val grid = rows?.let { GridModel(it, columnCount, viewModelScope) }
            grid?.uiState?.first { it.isLoaded }
            val (oldGrid, oldSource, oldReader) = Triple(uiState.value.grid, source, reader)
            source = rows?.let { RowSource(it, columnCount, onClose = it::close) }
            reader = next
            mutableUiState.update { it.copy(grid = grid, sourceId = source?.let(sources::add)) }
            oldGrid?.close()
            oldSource?.close()
            if (oldReader !== next) oldReader?.close()
        }

        @AssistedFactory
        public interface Factory {
            public fun create(
                @Assisted("connection") connectionId: String,
                @Assisted("database") database: String?,
                @Assisted("key") key: String,
            ): KeyViewModel
        }

        private data class Wanted(
            val startsOver: Boolean = false,
            val revision: Int = 0,
        )
    }
