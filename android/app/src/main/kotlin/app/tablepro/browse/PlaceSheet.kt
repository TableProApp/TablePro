package app.tablepro.browse

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.model.browse.Places
import kotlinx.coroutines.launch

/** The databases or the schemas to switch between. A long list can be searched. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PlaceSheet(
    title: String,
    places: Places,
    onPick: (String) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val sheet = rememberBottomSheetState(SheetValue.Hidden)
    val scope = rememberCoroutineScope()
    var search by rememberSaveable { mutableStateOf("") }
    val own = places.names.dropLast(places.systemCount).matching(search)
    val system = places.names.takeLast(places.systemCount).matching(search)
    val pick = { name: String ->
        scope
            .launch { sheet.hide() }
            .invokeOnCompletion {
                onClose()
                onPick(name)
            }
        Unit
    }
    ModalBottomSheet(onDismissRequest = onClose, modifier = modifier, sheetState = sheet) {
        Text(
            title,
            Modifier.padding(horizontal = 24.dp).semantics { heading() },
            style = MaterialTheme.typography.titleLarge,
        )
        if (places.names.size > SEARCHED_FROM) {
            SearchField(
                search,
                onChange = { search = it },
                placeholder = stringResource(R.string.objects_search_places),
                modifier = Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 16.dp),
            )
        }
        LazyColumn(Modifier.padding(top = 8.dp)) {
            places(own, places.current, pick)
            if (system.isNotEmpty()) {
                item(contentType = "heading") { ListHeading(stringResource(R.string.objects_system_places)) }
                places(system, places.current, pick)
            }
            if (own.isEmpty() && system.isEmpty()) {
                item { Text(stringResource(R.string.objects_not_found, search.trim()), Modifier.padding(24.dp)) }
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

private fun List<String>.matching(search: String) =
    search.trim().let { text -> filter { it.contains(text, ignoreCase = true) } }

private const val SEARCHED_FROM = 10
