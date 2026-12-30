package app.tablepro.benchmark

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.TextRange
import androidx.lifecycle.lifecycleScope
import app.tablepro.interop.SqlSyntax
import app.tablepro.interop.TableProCore
import app.tablepro.query.SqlField
import app.tablepro.query.SqlReader
import app.tablepro.theme.TableProTheme
import dagger.hilt.android.AndroidEntryPoint
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import javax.inject.Inject

/** The SQL editor alone, with as many characters as the benchmark asks for and the caret after the last one. */
@AndroidEntryPoint
class EditorActivity : ComponentActivity() {
    @Inject
    lateinit var core: Deferred<TableProCore>

    private var reader by mutableStateOf<SqlReader?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        lifecycleScope.launch {
            core.await()
            val syntax = SqlSyntax("postgres")
            reader =
                SqlReader(
                    tokens = { text -> withContext(Dispatchers.Default) { syntax.tokens(text.toString()) } },
                    statementAt = { text, caret -> TextRange(text.lastIndexOf('\n', caret - 1) + 1, text.length) },
                )
        }
        val text = script(intent.getIntExtra("length", 0))
        setContent {
            val field = remember { TextFieldState(text) }
            val focus = remember { FocusRequester() }
            TableProTheme {
                Scaffold { insets ->
                    reader?.let {
                        SqlField(field, it, Modifier.padding(insets).fillMaxSize().focusRequester(focus))
                        LaunchedEffect(Unit) { focus.requestFocus() }
                    }
                }
            }
        }
    }

    private fun script(length: Int): String {
        val statement = "SELECT id, name, 'a city' AS kind FROM cities WHERE population > 100000;\n"
        return statement.repeat(length / statement.length + 1).take(length)
    }
}
