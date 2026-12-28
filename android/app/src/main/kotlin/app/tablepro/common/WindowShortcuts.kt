package app.tablepro.common

import android.view.View
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalView

/**
 * Keys that work wherever the focus is, or without one. Compose gives a key only to what has the focus, and after a
 * touch nothing may have it. What is focused can't take such a key for itself. [onKey] says whether it was one.
 */
@Composable
internal fun Modifier.windowShortcuts(onKey: (KeyEvent) -> Boolean): Modifier {
    val view = LocalView.current
    val currentOnKey by rememberUpdatedState(onKey)
    DisposableEffect(view) {
        val listener = View.OnUnhandledKeyEventListener { _, event -> currentOnKey(KeyEvent(event)) }
        view.addOnUnhandledKeyEventListener(listener)
        onDispose { view.removeOnUnhandledKeyEventListener(listener) }
    }
    return onPreviewKeyEvent { currentOnKey(it) }
}
