package app.tablepro.grid

import android.content.res.Resources
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.KeyboardShortcutInfo
import app.tablepro.R

/** What [GridInput] does on a key, for the system's Keyboard Shortcuts Helper. */
internal fun gridShortcuts(resources: Resources): KeyboardShortcutGroup {
    val shortcuts =
        listOf(
            Triple(R.string.grid_open_row, KeyEvent.KEYCODE_ENTER, 0),
            Triple(R.string.grid_select_row, KeyEvent.KEYCODE_SPACE, 0),
            Triple(R.string.grid_select_all, KeyEvent.KEYCODE_A, KeyEvent.META_CTRL_ON),
            Triple(R.string.grid_clear_selection, KeyEvent.KEYCODE_ESCAPE, 0),
            Triple(R.string.grid_copy, KeyEvent.KEYCODE_C, KeyEvent.META_CTRL_ON),
            Triple(R.string.grid_more, KeyEvent.KEYCODE_F10, KeyEvent.META_SHIFT_ON),
            Triple(R.string.grid_go_first_column, KeyEvent.KEYCODE_MOVE_HOME, 0),
            Triple(R.string.grid_go_last_column, KeyEvent.KEYCODE_MOVE_END, 0),
            Triple(R.string.grid_go_first_row, KeyEvent.KEYCODE_MOVE_HOME, KeyEvent.META_CTRL_ON),
            Triple(R.string.grid_go_last_row, KeyEvent.KEYCODE_MOVE_END, KeyEvent.META_CTRL_ON),
        )
    return KeyboardShortcutGroup(
        resources.getString(R.string.grid_shortcuts),
        shortcuts.map { (label, key, modifiers) -> KeyboardShortcutInfo(resources.getString(label), key, modifiers) },
    )
}
