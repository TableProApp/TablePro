package app.tablepro.query

import org.junit.Assert.assertEquals
import org.junit.Test

class EditTest {
    @Test
    fun `a color after the edit moves with its word`() {
        val edit = Edit.between("a FROM b", "abc FROM b")

        assertEquals(4..8, edit.moved(2, 6))
    }

    @Test
    fun `what is typed at the end of a word gets its color`() {
        assertEquals(0..6, Edit.between("SELEC x", "SELECT x").moved(0, 5))
    }

    @Test
    fun `a word that got shorter keeps its color`() {
        assertEquals(0..4, Edit.between("'abcd' x", "'ab' x").moved(0, 6))
    }

    @Test
    fun `a word that is gone has no color left`() {
        val range = Edit.between("x FROM y", "x y").moved(2, 6)

        assertEquals(0, range.last - range.first)
    }

    @Test
    fun `the same letter twice is one edit`() {
        assertEquals(4..8, Edit.between("aa FROM", "aaa FROM").moved(3, 7))
    }

    private fun Edit.moved(
        start: Int,
        end: Int,
    ) = startOf(start)..endOf(end)
}
