package app.tablepro.common

import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Says one thing at a time in a snackbar. A newer message takes the place of the last one instead of waiting for it. */
@Stable
class Messages(
    val host: SnackbarHostState,
    private val scope: CoroutineScope,
) {
    private var current: Job? = null

    /** The person went on to something else, where the message would come back as old news. */
    fun clear() {
        current?.cancel()
    }

    fun show(
        text: String,
        actionLabel: String? = null,
        onAction: () -> Unit = {},
    ) {
        clear()
        current =
            scope.launch {
                val duration = if (actionLabel == null) SnackbarDuration.Short else SnackbarDuration.Long
                val result = host.showSnackbar(text, actionLabel, duration = duration)
                if (result == SnackbarResult.ActionPerformed) onAction()
            }
    }
}

/** It outlives the screens it is handed to, so a message that starts on one can end on the next. */
@Composable
fun rememberMessages(): Messages {
    val scope = rememberCoroutineScope()
    return remember { Messages(SnackbarHostState(), scope) }
}

/** Says once that [deleted] went, and offers it back for as long as the message is there. */
@Composable
internal fun UndoSnackbar(
    deleted: Any?,
    words: String,
    onUndo: () -> Unit,
    onForget: () -> Unit,
    snackbar: SnackbarHostState,
) {
    if (deleted == null) return
    val currentOnUndo by rememberUpdatedState(onUndo)
    val currentOnForget by rememberUpdatedState(onForget)
    val undo = stringResource(R.string.undo)
    LaunchedEffect(deleted) {
        when (snackbar.showSnackbar(words, actionLabel = undo, duration = SnackbarDuration.Long)) {
            SnackbarResult.ActionPerformed -> currentOnUndo()
            SnackbarResult.Dismissed -> currentOnForget()
        }
    }
}
