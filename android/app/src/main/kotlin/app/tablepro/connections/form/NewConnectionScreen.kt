package app.tablepro.connections.form

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.scrollingContent
import app.tablepro.connections.EngineIcon
import app.tablepro.model.connections.form.EngineChoice
import app.tablepro.model.connections.form.EngineChoiceViewModel

@Composable
fun NewConnectionScreen(
    onBack: () -> Unit,
    onChoose: (engineId: String) -> Unit,
    viewModel: EngineChoiceViewModel = hiltViewModel(),
) {
    val engines by viewModel.engines.collectAsStateWithLifecycle()
    NewConnectionScreen(engines, onBack, onChoose)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewConnectionScreen(
    engines: List<EngineChoice>,
    onBack: () -> Unit,
    onChoose: (engineId: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Scaffold(
        modifier = modifier,
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.connection_new)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_close), stringResource(R.string.close))
                    }
                },
            )
        },
    ) { insets ->
        Column(Modifier.scrollingContent(insets).wrapContentWidth().widthIn(max = 640.dp)) {
            Text(
                stringResource(R.string.form_new_engine),
                Modifier.padding(horizontal = 16.dp, vertical = 8.dp).semantics { heading() },
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.titleSmall,
            )
            engines.forEach { engine ->
                ListItem(
                    onClick = { onChoose(engine.id) },
                    leadingContent = { EngineIcon(engine.id, color = null) },
                    supportingContent = {
                        val hint = if (engine.isFile) R.string.engine_file_hint else R.string.engine_server_hint
                        Text(stringResource(hint))
                    },
                ) { Text(engine.name) }
            }
        }
    }
}
