package app.tablepro.query

import android.content.res.Resources
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.KeyboardShortcutInfo
import app.tablepro.R

/** What [onKey] and the workspace do on a key, for the system's Keyboard Shortcuts Helper. */
internal fun queryShortcuts(resources: Resources): KeyboardShortcutGroup {
    val shortcuts =
        listOf(
            Triple(R.string.query_new, KeyEvent.KEYCODE_N, KeyEvent.META_CTRL_ON),
            Triple(R.string.query_run_statement, KeyEvent.KEYCODE_ENTER, KeyEvent.META_CTRL_ON),
            Triple(R.string.query_run_all, KeyEvent.KEYCODE_ENTER, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON),
            Triple(R.string.query_stop, KeyEvent.KEYCODE_PERIOD, KeyEvent.META_CTRL_ON),
        )
    return KeyboardShortcutGroup(
        resources.getString(R.string.workspace_queries),
        shortcuts.map { (label, key, modifiers) -> KeyboardShortcutInfo(resources.getString(label), key, modifiers) },
    )
}
