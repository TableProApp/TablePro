package app.tablepro.grid

import app.tablepro.interop.hostCore
import app.tablepro.model.grid.GridModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.rules.ExternalResource
import org.junit.rules.TemporaryFolder
import java.io.File

/** A grid of 200 orders, from the real core and SQLite: id, item, total and note, where every note is NULL. */
class SampleRows : ExternalResource() {
    private val folder = TemporaryFolder()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var closing: suspend () -> Unit = {}
    lateinit var grid: GridModel
        private set

    override fun before() =
        runBlocking {
            folder.create()
            val session =
                hostCore(folder.newFolder()).sessions.openFile(File(folder.root, "orders.sqlite").path, create = true)
            val editor = session.openEditor()
            val run = editor.run(ORDERS)
            run.outcome()
            closing = {
                run.close()
                editor.close()
                session.close()
            }
            grid = GridModel(checkNotNull(run.resultSet(0)), columnCount = 4, scope, keyColumn = 0)
            grid.uiState.first { it.isFinished }
            Unit
        }

    override fun after() =
        runBlocking {
            scope.cancel()
            closing()
            folder.delete()
        }

    private companion object {
        const val ORDERS =
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200) " +
                "SELECT i AS id, 'Item ' || i AS item, i * 1.5 AS total, NULL AS note FROM n"
    }
}
