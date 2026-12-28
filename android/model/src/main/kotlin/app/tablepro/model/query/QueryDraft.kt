package app.tablepro.model.query

import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds

public sealed interface DraftState {
    public data object Loading : DraftState

    /** [text] is what the text field starts with. What is typed after that does not come back here. */
    public data class Ready(
        public val text: String,
    ) : DraftState

    /** The file is there and can't be read, so nothing is written over it. */
    public data class Unreadable(
        public val error: TableProException,
    ) : DraftState
}

/** The text of one query on disk. A write outlives the screen, so [process] does it, and never two at once. */
internal class QueryDraft(
    private val key: QueryKey,
    private val core: Deferred<TableProCore>,
    private val process: CoroutineScope,
    private val pause: Duration = 500.milliseconds,
) {
    private val mutableState = MutableStateFlow<DraftState>(DraftState.Loading)
    val state: StateFlow<DraftState> = mutableState.asStateFlow()

    private val writing = Mutex()
    private var isDeleted = false
    private var pending: Job? = null

    @Volatile
    private var unsaved: CharSequence? = null

    /** Reads it for a screen that opens, with what the one before it left unwritten. */
    suspend fun load() {
        // What the last screen started with is old by now.
        mutableState.value = DraftState.Loading
        write()
        mutableState.value =
            try {
                DraftState.Ready(read().orEmpty())
            } catch (error: TableProException) {
                DraftState.Unreadable(error)
            }
    }

    /** Keeps the file that can't be read under another name and starts with no text. */
    suspend fun startOver() {
        try {
            core.await().drafts.moveAside(key.connectionId, key.id)
        } catch (error: TableProException) {
            mutableState.value = DraftState.Unreadable(error)
            return
        }
        load()
    }

    /** Writes [text] once the typing pauses. */
    fun change(text: CharSequence) {
        unsaved = text
        pending?.cancel()
        pending =
            process.launch {
                delay(pause)
                write()
            }
    }

    /** Writes what is left now, for a screen that goes. */
    fun save() {
        pending?.cancel()
        if (unsaved != null) process.launch { write() }
    }

    /** Deletes it, and nothing typed before comes back. Returns the text it had, or null when it can't be read. */
    suspend fun delete(): String? {
        pending?.cancel()
        write()
        return writing.withLock {
            val text =
                try {
                    read()
                } catch (_: TableProException) {
                    null
                }
            core.await().drafts.delete(key.connectionId, key.id)
            isDeleted = true
            text
        }
    }

    private suspend fun read() = core.await().drafts.read(key.connectionId, key.id)

    private suspend fun write(): Unit =
        writing.withLock {
            val text = unsaved?.takeUnless { isDeleted } ?: return
            try {
                val drafts = core.await().drafts
                if (text.isBlank()) {
                    drafts.delete(key.connectionId, key.id)
                } else {
                    drafts.write(key.connectionId, key.id, text.toString())
                }
                if (unsaved === text) unsaved = null
            } catch (_: TableProException) {
                // The disk is full or gone. The text is still in the field, and the next pause tries again.
            }
        }
}
