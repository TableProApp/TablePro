package app.tablepro.common

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material3.AppBarRow
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import app.tablepro.R
import app.tablepro.interop.Environment
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterNot

/**
 * The bar over a page. Under the title are [detail] and [place]. A page that [closes] is a form, or beside the page it
 * was opened from.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PageBar(
    title: String,
    modifier: Modifier = Modifier,
    place: Place? = null,
    detail: String = "",
    onBack: (() -> Unit)? = null,
    closes: Boolean = false,
    scrolling: TopAppBarScrollBehavior? = null,
    actions: @Composable RowScope.() -> Unit = {},
) = TopAppBar(
    title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
    subtitle = {
        val text = listOf(detail, place?.text.orEmpty()).filter(String::isNotEmpty).joinToString(SEPARATOR)
        PlaceLine(place?.environment ?: Environment.None, text)
    },
    modifier = modifier,
    navigationIcon = { if (onBack != null) BackButton(onBack, closes) },
    actions = actions,
    colors = barColors(),
    scrollBehavior = scrolling,
)

@Composable
internal fun BackButton(
    onClick: () -> Unit,
    closes: Boolean = false,
) = BarButton(
    if (closes) R.drawable.ic_close else R.drawable.ic_arrow_back,
    stringResource(if (closes) R.string.close else R.string.back),
    onClick,
)

/** Takes a bar's place while things are picked. [title] is how many. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PickedBar(
    title: String,
    onClear: () -> Unit,
    modifier: Modifier = Modifier,
    actions: @Composable RowScope.() -> Unit,
) = TopAppBar(
    title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
    modifier = modifier,
    navigationIcon = { BarButton(R.drawable.ic_close, stringResource(R.string.clear_selection), onClear) },
    actions = actions,
    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
)

@Composable
internal fun BarButton(
    @DrawableRes icon: Int,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) = IconButton(onClick, modifier, enabled) { Icon(painterResource(icon), label) }

/** One thing a page can do, as its bar or the menu there shows it. */
class BarAction(
    val label: String,
    @param:DrawableRes val icon: Int,
    val enabled: Boolean = true,
    val onClick: () -> Unit,
)

/**
 * What a page can do, in its bar. The first [shown] are buttons and the rest is in the menu. Large text leaves room for
 * one beside the title.
 */
@Composable
internal fun BarActions(
    shown: Int,
    actions: List<BarAction>,
    modifier: Modifier = Modifier,
) = AppBarRow(
    overflowIndicator = { menu ->
        BarButton(R.drawable.ic_more_vert, stringResource(R.string.more_options), onClick = menu::show)
    },
    modifier = modifier,
    // The three dots count too.
    maxItemCount = (if (isLargeText()) minOf(shown, 1) else shown) + 1,
) {
    actions.forEach { action ->
        // Material's own item leaves the name of its button to the icon, which would be read twice in the menu.
        customItem(
            appbarContent = { BarButton(action.icon, action.label, action.onClick, enabled = action.enabled) },
            menuContent = { menu ->
                MenuAction(action.label, menu::dismiss, action.icon, action.enabled, action.onClick)
            },
        )
    }
}

/** [barScrolling] over [list]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun rememberBarScrolling(list: LazyListState): TopAppBarScrollBehavior {
    val scrolling = barScrolling()
    // The bar only counts what was scrolled, so it does not hear that the list has become another one.
    LaunchedEffect(scrolling, list) {
        snapshotFlow { list.canScrollBackward }.filterNot { it }.collect { scrolling.state.contentOffset = 0f }
    }
    return scrolling
}

/** Whether a [MoreMenu] is open, for a row that opens it on a right-click too. */
@Stable
internal class MenuState {
    var isOpen by mutableStateOf(false)
}

@Composable
internal fun rememberMenuState(): MenuState = remember { MenuState() }

/** The three dots. [items] get what closes the menu. */
@Composable
internal fun MoreMenu(
    modifier: Modifier = Modifier,
    label: String = stringResource(R.string.more_options),
    state: MenuState = rememberMenuState(),
    items: @Composable ColumnScope.(close: () -> Unit) -> Unit,
) {
    val close = { state.isOpen = false }
    Box(modifier) {
        BarButton(R.drawable.ic_more_vert, label, onClick = { state.isOpen = true })
        DropdownMenu(expanded = state.isOpen, onDismissRequest = close) { items(close) }
    }
}

@Composable
internal fun MenuAction(
    label: String,
    close: () -> Unit,
    @DrawableRes icon: Int? = null,
    enabled: Boolean = true,
    onClick: () -> Unit,
) = DropdownMenuItem(
    text = { Text(label) },
    onClick = {
        close()
        onClick()
    },
    leadingIcon = icon?.let { { Icon(painterResource(it), contentDescription = null) } },
    enabled = enabled,
)

/**
 * Narrows the list below it. Material's own search bar opens over the screen, and here the list is the result. The
 * text is the field's own: one that comes back from a view model late takes a letter away from who types fast.
 */
@OptIn(ExperimentalLayoutApi::class, ExperimentalMaterial3Api::class)
@Composable
internal fun SearchField(
    field: TextFieldState,
    label: String,
    modifier: Modifier = Modifier,
    onSearch: (String) -> Unit = {},
) {
    val currentOnSearch by rememberUpdatedState(onSearch)
    LaunchedEffect(field) { snapshotFlow { field.text.toString() }.drop(1).collect { currentOnSearch(it) } }
    val focus = LocalFocusManager.current
    var isFocused by remember { mutableStateOf(false) }
    // Back closes the keyboard first, as it does everywhere.
    BackHandler(isFocused && field.text.isNotEmpty() && !WindowInsets.isImeVisible) { field.clearText() }
    val ground = MaterialTheme.colorScheme.surfaceContainerHigh
    TextField(
        state = field,
        modifier = modifier.onFocusChanged { isFocused = it.isFocused }.semantics { contentDescription = label },
        // The field has the same name, and it keeps it once there is text.
        placeholder = { Text(label, Modifier.clearAndSetSemantics {}) },
        leadingIcon = { Icon(painterResource(R.drawable.ic_search), contentDescription = null) },
        trailingIcon = {
            if (field.text.isNotEmpty()) {
                BarButton(R.drawable.ic_close, stringResource(R.string.clear_search), onClick = { field.clearText() })
            }
        },
        lineLimits = TextFieldLineLimits.SingleLine,
        keyboardOptions =
            KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = false,
                imeAction = ImeAction.Search,
            ),
        onKeyboardAction = { focus.clearFocus() },
        shape = SearchBarDefaults.inputFieldShape,
        colors =
            TextFieldDefaults.colors(
                focusedContainerColor = ground,
                unfocusedContainerColor = ground,
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
            ),
    )
}

/** For what stays in place beside a camera cutout, while a list scrolls under the bottom of the window. */
@Composable
internal fun PaddingValues.sides(): PaddingValues {
    val direction = LocalLayoutDirection.current
    return PaddingValues(start = calculateStartPadding(direction), end = calculateEndPadding(direction))
}

/** What is left for a list to scroll under, once something above it took the top. */
@Composable
internal fun PaddingValues.withoutTop(): PaddingValues {
    val direction = LocalLayoutDirection.current
    return PaddingValues(
        start = calculateStartPadding(direction),
        end = calculateEndPadding(direction),
        bottom = calculateBottomPadding(),
    )
}
