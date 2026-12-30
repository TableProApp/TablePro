package app.tablepro.benchmark

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.lifecycleScope
import app.tablepro.grid.DataGrid
import app.tablepro.interop.TableProCore
import app.tablepro.model.grid.GridModel
import app.tablepro.theme.TableProTheme
import dagger.hilt.android.AndroidEntryPoint
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.launch
import java.io.File
import javax.inject.Inject

/** The data grid alone, over rows the engine makes up. It keeps what it opens until the benchmark ends the process. */
@AndroidEntryPoint
class GridActivity : ComponentActivity() {
    @Inject
    lateinit var core: Deferred<TableProCore>

    private var grid by mutableStateOf<GridModel?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        lifecycleScope.launch { grid = readRows() }
        setContent {
            TableProTheme {
                Scaffold { insets ->
                    grid?.let { DataGrid(it, onOpenRow = {}, Modifier.padding(insets)) }
                }
            }
        }
    }

    private suspend fun readRows(): GridModel {
        val file = File(cacheDir, "benchmark.sqlite")
        val run =
            core
                .await()
                .sessions
                .openFile(file.path, create = !file.exists())
                .openEditor()
                .run(ROWS)
        run.outcome()
        return GridModel(checkNotNull(run.resultSet(0)), COLUMNS, lifecycleScope, keyColumn = 0)
    }

    private companion object {
        const val COLUMNS = 30

        val ROWS =
            """
            WITH RECURSIVE place(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM place WHERE n < 1000)
            SELECT n AS id, ${(1..<COLUMNS).joinToString { "${value(it)} AS column_$it" }} FROM place
            """.trimIndent()

        fun value(column: Int) =
            when (column % 5) {
                0 -> "n * $column"
                1 -> "'City ' || (n * $column % 97)"
                2 -> "CASE WHEN n % 3 = 0 THEN NULL ELSE date('2025-01-01', '+' || n || ' days') END"
                3 -> "round(n * $column / 7.0, 2)"
                else -> "'A longer note about row ' || n || ' that runs past the end of its column'"
            }
    }
}
