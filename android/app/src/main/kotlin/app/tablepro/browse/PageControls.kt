package app.tablepro.browse

import android.icu.text.NumberFormat
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.byValue
import androidx.compose.foundation.text.input.maxLengthReject
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.BottomAppBar
import androidx.compose.material3.BottomAppBarDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.FloatingActionButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.OptionsSheet
import app.tablepro.common.isLargeText
import app.tablepro.common.isWindowOnItsSide
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.RowCount

/** What a person can ask of the pages of a table. */
class PageActions(
    val onPrevious: () -> Unit = {},
    val onNext: () -> Unit = {},
    val onGoTo: (Long) -> Unit = {},
    val onResize: (Int) -> Unit = {},
    val onCount: () -> Unit = {},
)

/** The pages around the one on the screen, which rows it has, and the button that adds a row. */
@Composable
internal fun PagesBar(
    uiState: PagesUiState,
    actions: PageActions,
    areOptionsOpen: Boolean,
    onOpenOptions: (Boolean) -> Unit,
    onAdd: (() -> Unit)?,
    modifier: Modifier = Modifier,
) = BottomAppBar(
    modifier = modifier,
    actions = { PageButtons(uiState, actions, areOptionsOpen, onOpenOptions) },
    floatingActionButton =
        onAdd?.let {
            {
                FloatingActionButton(
                    onClick = it,
                    containerColor = BottomAppBarDefaults.bottomAppBarFabColor,
                    elevation = FloatingActionButtonDefaults.bottomAppBarFabElevation(),
                ) {
                    Icon(painterResource(R.drawable.ic_add), stringResource(R.string.table_add_row))
                }
            }
        },
)

/** Which page of a table is on the screen, and what is known of the others. */
@Immutable
class PagesUiState(
    val view: PageView,
    val rowsShown: Int,
    val hasNext: Boolean,
    val rowCount: RowCount,
    val canSeek: Boolean,
)

/**
 * Back, the rows on the screen with the options for pages behind them, and on. The page keeps [areOptionsOpen], since
 * turning the device moves these from one of its bars to the other.
 */
@Composable
internal fun RowScope.PageButtons(
    uiState: PagesUiState,
    actions: PageActions,
    areOptionsOpen: Boolean,
    onOpenOptions: (Boolean) -> Unit,
) {
    val range = rangeText(uiState.view, uiState.rowsShown, uiState.rowCount)
    val label = stringResource(R.string.table_page_options, range)
    BarButton(
        R.drawable.ic_chevron_left,
        stringResource(R.string.table_previous_page),
        actions.onPrevious,
        enabled = uiState.view.offset > 0,
    )
    Box(Modifier.weight(1f, fill = false)) {
        TextButton(onClick = { onOpenOptions(true) }, contentPadding = PaddingValues(horizontal = 12.dp)) {
            Text(
                // How many there are is a tap away, and the rows here are not.
                if (isLargeText() ||
                    isWindowOnItsSide()
                ) {
                    rangeText(uiState.view, uiState.rowsShown, RowCount.Unknown)
                } else {
                    range
                },
                Modifier.semantics { contentDescription = label },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (areOptionsOpen) {
            PagesSheet(uiState.view, uiState.canSeek, uiState.rowCount, actions, onClose = { onOpenOptions(false) })
        }
    }
    BarButton(
        R.drawable.ic_chevron_right,
        stringResource(R.string.table_next_page),
        actions.onNext,
        enabled = uiState.hasNext,
    )
}

@Composable
private fun rangeText(
    view: PageView,
    rowsShown: Int,
    rowCount: RowCount,
): String {
    val first = if (rowsShown == 0) view.offset else view.offset + 1
    val last = view.offset + rowsShown
    return when (rowCount) {
        is RowCount.Exactly -> {
            stringResource(R.string.table_range_of, first.text(), last.text(), rowCount.rows.text())
        }

        is RowCount.About -> {
            // An old estimate can be below what is on the screen.
            if (rowCount.rows < last) {
                stringResource(R.string.table_range, first.text(), last.text())
            } else {
                stringResource(R.string.table_range_of_about, first.text(), last.text(), rowCount.rows.text())
            }
        }

        RowCount.Unknown, RowCount.Counting -> {
            stringResource(R.string.table_range, first.text(), last.text())
        }
    }
}

/** How many rows a page has, which page it is, and how many rows there are. */
@Composable
internal fun PagesSheet(
    view: PageView,
    canSeek: Boolean,
    rowCount: RowCount,
    actions: PageActions,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    OptionsSheet(onClose, modifier) { close ->
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            SheetHeading(stringResource(R.string.table_page_size))
            PageSizes(view.size, actions.onResize)
            if (canSeek) {
                SheetHeading(stringResource(R.string.table_go_to_page))
                GoToPage(view, rowCount) { page -> close { actions.onGoTo(page) } }
            }
            SheetHeading(stringResource(R.string.table_all_rows))
            RowCountLine(rowCount, actions.onCount)
        }
    }
}

/** Beside each other, or one under the other when large text would break the numbers. */
@Composable
private fun PageSizes(
    current: Int,
    onPick: (Int) -> Unit,
) {
    if (isLargeText()) {
        Column(Modifier.selectableGroup()) {
            PageView.SIZES.forEach { size ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .selectable(size == current, role = Role.RadioButton) { onPick(size) },
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    RadioButton(selected = size == current, onClick = null)
                    Text(size.toLong().text())
                }
            }
        }
        return
    }
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        PageView.SIZES.forEachIndexed { index, size ->
            SegmentedButton(
                selected = size == current,
                onClick = { onPick(size) },
                shape = SegmentedButtonDefaults.itemShape(index, PageView.SIZES.size),
                contentPadding = PaddingValues(horizontal = 4.dp),
            ) { Text(size.toLong().text(), maxLines = 1) }
        }
    }
}

@Composable
private fun SheetHeading(text: String) =
    Text(text, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)

@Composable
private fun GoToPage(
    view: PageView,
    rowCount: RowCount,
    onGo: (Long) -> Unit,
) {
    val field = rememberTextFieldState(view.number.toString())
    val page = field.text.toString().toLongOrNull() ?: 0
    val go = { if (page > 0) onGo(page) }
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        val label = stringResource(R.string.table_go_to_page)
        OutlinedTextField(
            field,
            Modifier.width(120.dp).semantics { contentDescription = label },
            inputTransformation =
                InputTransformation.maxLengthReject(MAX_PAGE_DIGITS).byValue { old, new ->
                    if (new.all(Char::isDigit)) new else old
                },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Go),
            onKeyboardAction = { go() },
            lineLimits = TextFieldLineLimits.SingleLine,
        )
        when (rowCount) {
            is RowCount.Exactly -> {
                Text(stringResource(R.string.table_page_of, view.pages(rowCount.rows).text()))
            }

            is RowCount.About -> {
                Text(stringResource(R.string.table_page_of_about, view.pages(rowCount.rows).text()))
            }

            RowCount.Unknown, RowCount.Counting -> {}
        }
        Button(onClick = go, enabled = page > 0) {
            Text(stringResource(R.string.table_go))
        }
    }
}

@Composable
private fun RowCountLine(
    rowCount: RowCount,
    onCount: () -> Unit,
) = FlowRow(
    Modifier.fillMaxWidth(),
    horizontalArrangement = Arrangement.spacedBy(16.dp),
    itemVerticalAlignment = Alignment.CenterVertically,
) {
    when (rowCount) {
        is RowCount.Exactly -> {
            Text(rowsText(R.plurals.table_row_count, rowCount.rows))
        }

        is RowCount.About -> {
            Text(rowsText(R.plurals.table_row_count_about, rowCount.rows))
        }

        RowCount.Counting -> {
            Text(stringResource(R.string.table_counting))
        }

        RowCount.Unknown -> {}
    }
    if (rowCount !is RowCount.Exactly) {
        FilledTonalButton(onClick = onCount, enabled = rowCount != RowCount.Counting) {
            Text(stringResource(R.string.table_count))
        }
    }
}

@Composable
private fun rowsText(
    plural: Int,
    rows: Long,
) = pluralStringResource(plural, rows.coerceAtMost(Int.MAX_VALUE.toLong()).toInt(), rows.text())

internal fun Long.text(): String = NumberFormat.getInstance().format(this)

private fun PageView.pages(rows: Long) = ((rows + size - 1) / size).coerceAtLeast(1)

private const val MAX_PAGE_DIGITS = 12
