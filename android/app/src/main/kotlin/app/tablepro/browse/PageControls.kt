package app.tablepro.browse

import android.icu.text.NumberFormat
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.byValue
import androidx.compose.foundation.text.input.maxLengthReject
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.then
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.BottomAppBar
import androidx.compose.material3.BottomAppBarDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.FloatingActionButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SheetValue
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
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

/** Which rows are on the screen, the pages around them, and the button that adds a row. [options] opens at the text. */
@Composable
internal fun PagesBar(
    view: PageView,
    rowsShown: Int,
    hasNext: Boolean,
    rowCount: RowCount,
    actions: PageActions,
    onOptions: () -> Unit,
    onAdd: (() -> Unit)?,
    modifier: Modifier = Modifier,
    options: @Composable () -> Unit = {},
) {
    val range = rangeText(view, rowsShown, rowCount)
    val label = stringResource(R.string.table_page_options, range)
    BottomAppBar(
        modifier = modifier,
        actions = {
            BarButton(
                R.drawable.ic_chevron_left,
                stringResource(R.string.table_previous_page),
                actions.onPrevious,
                enabled = view.offset > 0,
            )
            Box(Modifier.weight(1f, fill = false)) {
                TextButton(onClick = onOptions, contentPadding = PaddingValues(horizontal = 12.dp)) {
                    Text(
                        range,
                        Modifier.semantics { contentDescription = label },
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                options()
            }
            BarButton(
                R.drawable.ic_chevron_right,
                stringResource(R.string.table_next_page),
                actions.onNext,
                enabled = hasNext,
            )
        },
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
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                PageView.SIZES.forEachIndexed { index, size ->
                    SegmentedButton(
                        selected = size == view.size,
                        onClick = { actions.onResize(size) },
                        shape = SegmentedButtonDefaults.itemShape(index, PageView.SIZES.size),
                        // Large text needs the room.
                        contentPadding = PaddingValues(horizontal = 4.dp),
                        icon = {},
                    ) { Text(size.toLong().text(), maxLines = 1) }
                }
            }
            if (canSeek) {
                SheetHeading(stringResource(R.string.table_go_to_page))
                GoToPage(view, rowCount) { page -> close { actions.onGoTo(page) } }
            }
            SheetHeading(stringResource(R.string.table_all_rows))
            RowCountLine(rowCount, actions.onCount)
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
