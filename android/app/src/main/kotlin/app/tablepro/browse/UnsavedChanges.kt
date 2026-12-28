package app.tablepro.browse

import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.retain.retain
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.navigation3.runtime.NavKey
import app.tablepro.R
import app.tablepro.common.DiscardDialog

/** A way out of a row. It is what to do and not the code that does it, which is gone once the screen has turned. */
sealed interface Exit {
    /** Back from the form to the row. */
    data object Form : Exit

    data object Workspace : Exit

    data object Disconnect : Exit

    /** To [page], opened from [from]. */
    data class Open(
        val from: NavKey,
        val page: NavKey,
    ) : Exit

    /** Back from [page], or from what is open beside it. */
    data class Close(
        val page: NavKey,
    ) : Exit
}

/** Whether a row has something typed in it, for every way out of it: back, and whatever else is open beside it. */
@Stable
class UnsavedChanges internal constructor(
    changes: MutableState<Boolean>,
    asked: MutableState<Exit?>,
    private val onLeave: State<(Exit) -> Unit>,
) {
    internal var hasChanges by changes
    internal var asked by asked
        private set

    /** What [Exit.Form] does, from the form that is on the screen. */
    internal var onDiscard: () -> Unit = {}

    /** Takes [exit] at once, or after the person agreed to lose what they typed. */
    fun leave(exit: Exit) {
        if (hasChanges) asked = exit else take(exit)
    }

    internal fun stay() {
        asked = null
    }

    internal fun discard() {
        val exit = asked ?: return
        asked = null
        hasChanges = false
        take(exit)
    }

    private fun take(exit: Exit) = if (exit == Exit.Form) onDiscard() else onLeave.value(exit)
}

/** [onLeave] takes every way out but [Exit.Form]. */
@Composable
fun rememberUnsavedChanges(onLeave: (Exit) -> Unit = {}): UnsavedChanges {
    val changes = rememberSaveable { mutableStateOf(false) }
    val asked = retain { mutableStateOf<Exit?>(null) }
    val currentOnLeave = rememberUpdatedState(onLeave)
    return remember(changes, asked) { UnsavedChanges(changes, asked, currentOnLeave) }
}

/** The question [UnsavedChanges.leave] asks. */
@Composable
fun UnsavedChangesDialog(unsaved: UnsavedChanges) {
    if (unsaved.asked == null) return
    DiscardDialog(R.string.row_discard_title, onDiscard = unsaved::discard, onKeep = unsaved::stay)
}
