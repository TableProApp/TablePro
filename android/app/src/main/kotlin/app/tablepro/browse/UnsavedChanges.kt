package app.tablepro.browse

import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import app.tablepro.R
import app.tablepro.common.DiscardDialog

/** Whether a row has something typed in it, for every way out of it: back, and whatever else is open beside it. */
@Stable
class UnsavedChanges internal constructor(
    changes: MutableState<Boolean>,
) {
    internal var hasChanges by changes
    internal var leaving by mutableStateOf<(() -> Unit)?>(null)

    /** Does [action] at once, or after the person agreed to lose what they typed. */
    fun leave(action: () -> Unit) {
        if (hasChanges) leaving = action else action()
    }
}

@Composable
fun rememberUnsavedChanges(): UnsavedChanges {
    val changes = rememberSaveable { mutableStateOf(false) }
    return remember(changes) { UnsavedChanges(changes) }
}

/** The question [UnsavedChanges.leave] asks. */
@Composable
fun UnsavedChangesDialog(unsaved: UnsavedChanges) {
    val leaving = unsaved.leaving ?: return
    DiscardDialog(
        R.string.row_discard_title,
        onDiscard = {
            unsaved.leaving = null
            unsaved.hasChanges = false
            leaving()
        },
        onKeep = { unsaved.leaving = null },
    )
}
