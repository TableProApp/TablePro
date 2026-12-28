package app.tablepro.browse

import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.model.browse.DefinitionUiState
import app.tablepro.model.browse.DefinitionViewModel

@Composable
fun DefinitionScreen(
    name: String,
    place: Place,
    onBack: (() -> Unit)?,
    viewModel: DefinitionViewModel,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    DefinitionScreen(name, place, uiState, onBack, onRetry = viewModel::retry)
}

@Composable
fun DefinitionScreen(
    name: String,
    place: Place,
    uiState: DefinitionUiState,
    onBack: (() -> Unit)?,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Scaffold(modifier, topBar = { PageBar(name, place = place, onBack = onBack) }) { insets ->
        val content = Modifier.padding(insets)
        when (uiState) {
            DefinitionUiState.Loading -> {
                LoadingPlaceholder(stringResource(R.string.loading), content)
            }

            is DefinitionUiState.Failed -> {
                ErrorPlaceholder(stringResource(R.string.definition_failed), uiState.error, onRetry, content)
            }

            is DefinitionUiState.Loaded -> {
                val sql = uiState.sql
                if (sql == null) {
                    Placeholder(
                        icon = R.drawable.ic_data_object,
                        title = stringResource(R.string.definition_none),
                        modifier = content,
                        body = stringResource(R.string.definition_none_body),
                    )
                } else {
                    Sql(sql, Modifier.verticalScroll(rememberScrollState()).then(content).padding(16.dp))
                }
            }
        }
    }
}
