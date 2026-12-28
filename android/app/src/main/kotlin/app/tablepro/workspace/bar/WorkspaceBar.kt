package app.tablepro.workspace.bar

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.BackButton
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.PlaceLine
import app.tablepro.common.SEPARATOR
import app.tablepro.interop.Environment
import app.tablepro.model.browse.ObjectsUiState
import app.tablepro.model.browse.Places
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.workspace.ConnectionInfo

/** What the bar over the three lists says. */
@Immutable
class WorkspaceBarState(
    val connection: ConnectionItem? = null,
    val databases: Places? = null,
    val schemas: Places? = null,
    /** The engine numbers its databases, and a number alone says little. */
    val hasNumberedDatabases: Boolean = false,
    /** The person is choosing another database or schema. */
    val isChoosing: Boolean = false,
    val info: ConnectionInfo? = null,
) {
    constructor(connection: ConnectionItem?, objects: ObjectsUiState, isChoosing: Boolean, info: ConnectionInfo?) :
        this(connection, objects.databases, objects.schemas, objects.hasKeys, isChoosing, info)

    val hasPlaces: Boolean get() = databases != null || schemas != null
}

/** What a person can do in the bar. */
class WorkspaceBarActions(
    val onChoose: (isChoosing: Boolean) -> Unit = {},
    val onOpenDatabase: (String) -> Unit = {},
    val onOpenSchema: (String) -> Unit = {},
    val onShowInfo: () -> Unit = {},
    val onCloseInfo: () -> Unit = {},
    val onDisconnect: () -> Unit = {},
)

/**
 * The bar the three lists share. It says which connection and which place the window looks at, and a tap on that picks
 * another place. A list adds [actions], and [items] above the connection's own in the menu.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun WorkspaceBar(
    state: WorkspaceBarState,
    on: WorkspaceBarActions,
    onBack: () -> Unit,
    scrolling: TopAppBarScrollBehavior,
    modifier: Modifier = Modifier,
    items: @Composable ColumnScope.(close: () -> Unit) -> Unit = {},
    actions: @Composable RowScope.() -> Unit = {},
) = TopAppBar(
    title = {
        Box {
            Heading(state, on)
            if (state.isChoosing) {
                PlaceSheet(
                    state.databases,
                    state.schemas,
                    on.onOpenDatabase,
                    on.onOpenSchema,
                    onClose = { on.onChoose(false) },
                )
            }
        }
    },
    modifier = modifier,
    navigationIcon = { BackButton(onBack) },
    actions = {
        actions()
        Box {
            MoreMenu { close ->
                items(close)
                MenuAction(stringResource(R.string.connection_info), close, onClick = on.onShowInfo)
                MenuAction(stringResource(R.string.workspace_disconnect), close, onClick = on.onDisconnect)
            }
            val info = state.info
            if (info != null && state.connection != null) ConnectionInfoSheet(state.connection, info, on.onCloseInfo)
        }
    },
    scrollBehavior = scrolling,
)

/** Two lines that are one button, since a line of small text alone is too low to tap. */
@Composable
private fun Heading(
    state: WorkspaceBarState,
    on: WorkspaceBarActions,
) = Column(
    Modifier
        .clip(MaterialTheme.shapes.small)
        .clickable(
            enabled = state.hasPlaces,
            onClickLabel = stringResource(R.string.place_choose),
            role = Role.DropdownList,
        ) { on.onChoose(true) }
        .heightIn(min = 48.dp),
    verticalArrangement = Arrangement.Center,
) {
    Text(state.connection?.name.orEmpty(), maxLines = 1, overflow = TextOverflow.Ellipsis)
    CompositionLocalProvider(LocalContentColor provides MaterialTheme.colorScheme.onSurfaceVariant) {
        ProvideTextStyle(MaterialTheme.typography.labelMedium) {
            PlaceLine(state.connection?.environment ?: Environment.None, state.placeText()) {
                if (state.hasPlaces) {
                    Icon(
                        painterResource(R.drawable.ic_arrow_drop_down),
                        contentDescription = null,
                        Modifier.size(18.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun WorkspaceBarState.placeText(): String {
    val database =
        databases?.current?.let {
            if (hasNumberedDatabases) stringResource(R.string.objects_database_is, it) else it
        }
    return when {
        !hasPlaces -> connection?.address.orEmpty()
        database == null && schemas?.current == null -> stringResource(R.string.objects_choose_database)
        else -> listOfNotNull(database, schemas?.current).joinToString(SEPARATOR)
    }
}
