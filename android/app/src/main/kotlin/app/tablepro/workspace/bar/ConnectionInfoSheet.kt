package app.tablepro.workspace.bar

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.OptionsSheet
import app.tablepro.common.SheetTitle
import app.tablepro.connections.ConnectionFacts
import app.tablepro.connections.words
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.workspace.ConnectionInfo

/** What is saved about an open connection, and what it found when it opened. */
@Composable
internal fun ConnectionInfoSheet(
    connection: ConnectionItem,
    info: ConnectionInfo,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) = OptionsSheet(onClose, modifier) {
    val engine = info.server?.let { listOfNotNull(it.product, it.version).joinToString(" ") } ?: connection.engine
    SheetTitle(stringResource(R.string.connection_info))
    Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 8.dp, vertical = 8.dp)) {
        info.warnings.forEach { warning ->
            ListItem(
                leadingContent = { Icon(painterResource(R.drawable.ic_warning), contentDescription = null) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            ) { Text(warning.words()) }
        }
        ConnectionFacts(connection, engine)
    }
}
