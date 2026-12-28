package app.tablepro.grid

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class GridShortcutsTest {
    @Test
    fun `the system's shortcuts list names each key of the grid once`() {
        val group = gridShortcuts(RuntimeEnvironment.getApplication().resources)
        val keys = group.items.map { it.keycode to it.modifiers }

        assertEquals("Rows", group.label.toString())
        assertEquals(keys.distinct(), keys)
        assertTrue(KeyEvent.KEYCODE_A to KeyEvent.META_CTRL_ON in keys)
        assertTrue(group.items.all { !it.label.isNullOrBlank() })
    }
}
