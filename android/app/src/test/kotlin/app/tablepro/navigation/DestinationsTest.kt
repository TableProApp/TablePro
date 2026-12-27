package app.tablepro.navigation

import androidx.navigation3.runtime.NavKey
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.browse.PageView
import org.junit.Assert.assertEquals
import org.junit.Test

class DestinationsTest {
    private val backStack = mutableListOf<NavKey>(Connections)

    @Test
    fun `a double tap opens a connection once`() {
        repeat(2) { backStack.open(Workspace("1")) }

        assertEquals(listOf(Connections, Workspace("1")), backStack)
    }

    @Test
    fun `a double tap on back leaves the list`() {
        backStack.open(Workspace("1"))

        repeat(2) { backStack.leave(Workspace("1")) }

        assertEquals(listOf(Connections), backStack)
    }

    @Test
    fun `what is opened from a list takes the place of what was`() {
        val (list, orders, customers) = Triple(ObjectList, table("orders"), table("customers"))
        backStack[0] = list
        backStack.openFrom(list, orders)
        backStack.openFrom(orders, Definition(null, null, "f", ObjectKindTag.FUNCTION, null))

        repeat(2) { backStack.openFrom(list, customers) }

        assertEquals(listOf(list, customers), backStack)
    }

    @Test
    fun `leaving a page leaves what was opened from it`() {
        val orders = table("orders")
        backStack[0] = ObjectList
        backStack.openFrom(ObjectList, orders)
        backStack.openFrom(orders, Row(orders, sourceId = null, PageView(), place = 1))

        repeat(2) { backStack.leaveAll(orders) }

        assertEquals(listOf(ObjectList), backStack)
    }

    private fun table(name: String) = Table(database = null, schema = "public", name, ObjectKindTag.TABLE)
}
