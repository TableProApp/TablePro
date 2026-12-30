package app.tablepro.query

import android.os.Bundle
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.coerceIn
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.model.query.DraftState
import app.tablepro.model.query.QueryResults
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import javax.inject.Inject

/**
 * The text field of one query's page. It outlives a rotation, and the draft outlives the process. Only the caret is in
 * the saved state, which a long text would not fit in.
 */
@Stable
@HiltViewModel
class QueryText
    @Inject
    constructor(
        saved: SavedStateHandle,
    ) : ViewModel() {
        /** Null until the draft is read. */
        var field by mutableStateOf<TextFieldState?>(null)
            private set

        /** The results whose error the person closed. */
        var closedError by mutableStateOf<QueryResults?>(null)

        private val caret = saved.get<Bundle>(CARET)?.getIntArray(CARET)?.let { (start, end) -> TextRange(start, end) }
        private var started: DraftState.Ready? = null
        private var ran: Pair<String, TextRange>? = null
        private var typing: Job? = null

        init {
            saved.setSavedStateProvider(CARET) {
                val now = field?.selection ?: caret
                Bundle().apply { if (now != null) putIntArray(CARET, intArrayOf(now.start, now.end)) }
            }
        }

        /** Puts [draft] in the field, unless that is what it has. */
        fun start(
            draft: DraftState.Ready,
            onType: (CharSequence) -> Unit,
        ) {
            if (draft === started) return
            started = draft
            if (field?.text?.contentEquals(draft.text) == true) return
            val end = draft.text.length
            val field = TextFieldState(draft.text, caret?.coerceIn(0, end) ?: TextRange(end))
            this.field = field
            typing?.cancel()
            typing = viewModelScope.launch { snapshotFlow { field.text }.drop(1).collect { onType(it) } }
        }

        /** Remembers what the person was looking at when a run began. */
        fun runs() {
            ran = field?.let { it.text.toString() to it.selection }
        }

        /** Moves the caret to an error, unless the person has gone on writing since. */
        fun showError(place: Int) {
            val field = field ?: return
            val (text, selection) = ran ?: return
            if (selection == field.selection && field.text.contentEquals(text)) field.moveTo(place)
        }

        private companion object {
            const val CARET = "caret"
        }
    }

internal fun TextFieldState.moveTo(place: Int) = edit { placeCursorBeforeCharAt(place.coerceAtMost(length)) }
