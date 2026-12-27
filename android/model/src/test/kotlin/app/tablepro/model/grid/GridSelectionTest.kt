package app.tablepro.model.grid

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class GridSelectionTest {
    private val start = GridSelection(GridCell(4, 1))

    @Test
    fun `moving keeps the rows that are picked`() {
        val moved = start.toggle(4).moveTo(GridCell(9, 2))

        assertEquals(GridCell(9, 2), moved.current)
        assertEquals(setOf(4), moved.rows)
    }

    @Test
    fun `a row picked twice is let go`() {
        val selection = start.toggle(4).toggle(6).toggle(4)

        assertEquals(setOf(6), selection.rows)
        assertEquals("the cell follows the row", GridCell(4, 1), selection.current)
    }

    @Test
    fun `a drag picks from where it began and gives back what it no longer covers`() {
        val dragged = start.toggle(20).toggle(4).extendTo(8)
        assertEquals((4..8).toSet() + 20, dragged.rows)

        assertEquals(setOf(2, 3, 4, 20), dragged.extendTo(2).rows)
    }

    @Test
    fun `Shift with nothing picked starts at the current row`() {
        assertEquals(setOf(4, 5), start.extendTo(5).rows)
        assertEquals(
            "a new range starts where the cell moved to",
            setOf(4, 5, 7, 8),
            start
                .extendTo(5)
                .moveTo(GridCell(7, 0))
                .extendTo(8)
                .rows,
        )
    }

    @Test
    fun `clearing keeps the cell`() {
        val cleared = start.selectAll(3).clear()

        assertFalse(cleared.isSelecting)
        assertEquals(GridCell(4, 1), cleared.current)
    }

    @Test
    fun `moves follow the order the columns are shown in and stop at the edges`() {
        val shown = listOf(2, 0, 1)

        fun GridCell?.go(move: GridMove) = moved(move, shown, rowCount = 100, page = 10)

        assertEquals(GridCell(0, 2), null.go(GridMove.Down))
        assertEquals(GridCell(5, 0), GridCell(5, 2).go(GridMove.End))
        assertEquals(GridCell(5, 2), GridCell(5, 2).go(GridMove.Start))
        assertEquals(GridCell(5, 1), GridCell(5, 2).go(GridMove.RowEnd))
        assertEquals(GridCell(5, 2), GridCell(5, 1).go(GridMove.RowStart))
        assertEquals(GridCell(15, 0), GridCell(5, 0).go(GridMove.PageDown))
        assertEquals(GridCell(0, 0), GridCell(5, 0).go(GridMove.PageUp))
        assertEquals(GridCell(99, 0), GridCell(98, 0).go(GridMove.PageDown))
        assertEquals(GridCell(99, 0), GridCell(5, 0).go(GridMove.Bottom))
        assertEquals(GridCell(0, 0), GridCell(5, 0).go(GridMove.Top))
        assertNull(GridCell(5, 0).moved(GridMove.Down, shown, rowCount = 0, page = 10))
    }
}
