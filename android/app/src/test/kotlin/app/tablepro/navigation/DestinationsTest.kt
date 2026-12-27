package app.tablepro.navigation

import androidx.navigation3.runtime.NavKey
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
}
