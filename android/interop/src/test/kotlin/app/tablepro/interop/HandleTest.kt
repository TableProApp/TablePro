package app.tablepro.interop

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class HandleTest {
    private var closes = 0
    private val handle = Handle(AutoCloseable { closes += 1 })

    @Test
    fun `a closed handle is given to nobody`() {
        handle.close()

        assertThrows(IllegalStateException::class.java) { handle.borrow {} }
        assertEquals(1, closes)
    }

    @Test
    fun `closing waits for the last borrower and happens once`() {
        handle.borrow {
            handle.borrow { handle.close() }
            assertEquals(0, closes)
        }
        handle.close()

        assertEquals(1, closes)
    }
}
