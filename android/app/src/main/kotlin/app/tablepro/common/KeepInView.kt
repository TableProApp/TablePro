package app.tablepro.common

import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import kotlinx.coroutines.flow.collectLatest

/**
 * Keeps the whole of a form's field above the keyboard while somebody types in it, with what is said under it. A text
 * field asks only for the line its cursor is in, and before the keyboard is there.
 */
@Composable
internal fun Modifier.keepInView(): Modifier {
    val place = remember { BringIntoViewRequester() }
    var hasFocus by remember { mutableStateOf(false) }
    // What is said under a field comes and goes while somebody types.
    var height by remember { mutableIntStateOf(0) }
    if (hasFocus) {
        val keyboard = WindowInsets.ime
        val density = LocalDensity.current
        LaunchedEffect(keyboard, density) {
            snapshotFlow { keyboard.getBottom(density) to height }.collectLatest { place.bringIntoView() }
        }
    }
    return bringIntoViewRequester(place).onSizeChanged { height = it.height }.onFocusChanged { hasFocus = it.hasFocus }
}
