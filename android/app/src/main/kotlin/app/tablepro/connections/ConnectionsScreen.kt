package app.tablepro.connections

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.connections.ConnectionsUiState
import app.tablepro.model.connections.ConnectionsViewModel

@Composable
fun ConnectionsScreen(
    onOpen: (connectionId: String) -> Unit,
    viewModel: ConnectionsViewModel = hiltViewModel(),
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    ConnectionsScreen(uiState, onOpen, onRetry = viewModel::retry)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectionsScreen(
    uiState: ConnectionsUiState,
    onOpen: (connectionId: String) -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            TopAppBar(title = { Text(stringResource(R.string.connections_title)) }, scrollBehavior = scrolling)
        },
    ) { insets ->
        when (uiState) {
            ConnectionsUiState.Loading -> {
                LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(insets))
            }

            is ConnectionsUiState.Failed -> {
                ErrorPlaceholder(
                    stringResource(R.string.connections_failed),
                    uiState.error,
                    onRetry,
                    Modifier.padding(insets),
                )
            }

            is ConnectionsUiState.Loaded -> {
                if (uiState.connections.isEmpty()) {
                    Placeholder(
                        icon = R.drawable.ic_database,
                        title = stringResource(R.string.connections_empty_title),
                        modifier = Modifier.padding(insets),
                        body = stringResource(R.string.connections_empty_body),
                    )
                } else {
                    ConnectionList(uiState.connections, onOpen, insets)
                }
            }
        }
    }
}

@Composable
private fun ConnectionList(
    connections: List<ConnectionItem>,
    onOpen: (connectionId: String) -> Unit,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    LazyColumn(modifier.fillMaxSize(), contentPadding = insets) {
        items(connections, key = ConnectionItem::id) { connection ->
            ListItem(
                onClick = { onOpen(connection.id) },
                supportingContent = {
                    Text(
                        stringResource(R.string.connection_engine_and_address, connection.engine, connection.address),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                leadingContent = { Icon(painterResource(R.drawable.ic_database), contentDescription = null) },
            ) {
                Text(connection.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}
