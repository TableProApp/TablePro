package app.tablepro.workspace.bar

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.ListHeading
import app.tablepro.common.OptionsSheet
import app.tablepro.common.SearchField
import app.tablepro.common.SheetTitle
import app.tablepro.model.browse.Places

/** The databases and the schemas to switch between, whichever the engine has. A long list can be searched. */
@Composable
internal fun PlaceSheet(
    databases: Places?,
    schemas: Places?,
    onOpenDatabase: (String) -> Unit,
    onOpenSchema: (String) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // The database comes first, unless there is one and what is missing is the schema.
    val startsWithSchemas = databases == null || (databases.current != null && schemas?.current == null)
    var showsSchemas by rememberSaveable { mutableStateOf(startsWithSchemas && schemas != null) }
    val places = (if (showsSchemas) schemas else databases) ?: return
    OptionsSheet(onClose, modifier) { close ->
        SheetTitle(
            stringResource(if (showsSchemas) R.string.objects_choose_schema else R.string.objects_choose_database),
        )
        if (databases != null && schemas != null) KindChoice(showsSchemas, onChoose = { showsSchemas = it })
        key(showsSchemas) {
            PlaceList(places) { name ->
                close { if (showsSchemas) onOpenSchema(name) else onOpenDatabase(name) }
            }
        }
    }
}

@Composable
private fun KindChoice(
    showsSchemas: Boolean,
    onChoose: (showsSchemas: Boolean) -> Unit,
) = SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 16.dp)) {
    listOf(false to R.string.objects_database, true to R.string.objects_schema).forEachIndexed { index, (kind, label) ->
        SegmentedButton(
            selected = showsSchemas == kind,
            onClick = { onChoose(kind) },
            shape = SegmentedButtonDefaults.itemShape(index, 2),
        ) { Text(stringResource(label)) }
    }
}

@Composable
private fun PlaceList(
    places: Places,
    onPick: (String) -> Unit,
) {
    val search = rememberTextFieldState()
    val own = places.names.dropLast(places.systemCount).matching(search.text)
    val system = places.names.takeLast(places.systemCount).matching(search.text)
    Column {
        if (places.names.size > SEARCHED_FROM) {
            SearchField(
                search,
                stringResource(R.string.objects_search_places),
                Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 16.dp),
            )
        }
        LazyColumn(Modifier.padding(top = 8.dp)) {
            places(own, places.current, onPick)
            if (system.isNotEmpty()) {
                item(contentType = "heading") {
                    ListHeading(stringResource(R.string.objects_system_places), Modifier.padding(horizontal = 8.dp))
                }
                places(system, places.current, onPick)
            }
            if (own.isEmpty() && system.isEmpty()) {
                item { Text(stringResource(R.string.nothing_matches, search.text.trim()), Modifier.padding(24.dp)) }
            }
        }
    }
}

private fun LazyListScope.places(
    names: List<String>,
    current: String?,
    onPick: (String) -> Unit,
) = items(names, key = { it }, contentType = { "place" }) { name ->
    ListItem(
        selected = name == current,
        onClick = { onPick(name) },
        modifier = Modifier.padding(horizontal = 8.dp),
        trailingContent = {
            if (name == current) Icon(painterResource(R.drawable.ic_check), contentDescription = null)
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
    ) { Text(name) }
}

private fun List<String>.matching(search: CharSequence) =
    search.trim().let { text -> filter { it.contains(text, ignoreCase = true) } }

private const val SEARCHED_FROM = 10
