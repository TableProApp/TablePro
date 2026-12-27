package app.tablepro.model.connections

import app.cash.turbine.test
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.MainDispatcherRule
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration.Companion.seconds

class ConnectionsViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val starting = CompletableDeferred<TableProCore>()

    @Test
    fun `the list loads once the core has started and follows the library`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder())
            ConnectionsViewModel(starting).uiState.test {
                assertSame(ConnectionsUiState.Loading, awaitItem())

                starting.complete(core)
                assertEquals(ConnectionsUiState.Loaded(emptyList()), awaitItem())

                val file = sqliteConnection("People", File(folder.root, "people.sqlite"))
                val server =
                    file
                        .copy(
                            id = "0b7cb1a5-3f3c-4f0a-a3f0-9d1f8f0f6a51",
                            name = "Shop",
                            driverId = "postgres",
                            host = "::1",
                            port = 5432u,
                        )
                core.library.save(file)
                assertEquals(listOf(ConnectionItem(file.id, "People", "SQLite", "people.sqlite")), loaded(awaitItem()))
                core.library.save(server)
                assertEquals(
                    ConnectionItem(server.id, "Shop", "PostgreSQL", "[::1]:5432"),
                    loaded(awaitItem()).single { it.id == server.id },
                )
            }
        }

    @Test
    fun `a core that cannot start is shown, not thrown`() =
        runBlocking<Unit> {
            val error = TableProException.cancelled()
            starting.completeExceptionally(error)

            val state = ConnectionsViewModel(starting).uiState.first { it != ConnectionsUiState.Loading }

            assertEquals(error.code, (state as ConnectionsUiState.Failed).error.code)
        }

    @Test
    fun `a library that could not be read is read again on the next try`() =
        runBlocking<Unit> {
            val storage = folder.newFolder()
            starting.complete(hostCore(storage))
            val inTheWay = File(storage, "connections.json").also { it.mkdirs() }
            val connections = ConnectionsViewModel(starting)
            connections.uiState.first { it is ConnectionsUiState.Failed }

            inTheWay.delete()
            connections.retry()

            withTimeout(10.seconds) { connections.uiState.first { it == ConnectionsUiState.Loaded(emptyList()) } }
        }

    private fun loaded(state: ConnectionsUiState) = (state as ConnectionsUiState.Loaded).connections
}
