package app.tablepro.browse

import android.icu.text.MeasureFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.BottomAppBar
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarAction
import app.tablepro.common.BarActions
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.common.barScrolling
import app.tablepro.common.isWindowOnItsSide
import app.tablepro.common.rememberIsLate
import app.tablepro.common.withoutTop
import app.tablepro.ffi.KeyKindTag
import app.tablepro.ffi.KeyTtlTag
import app.tablepro.ffi.KeyWindowInfo
import app.tablepro.grid.DataRows
import app.tablepro.grid.SelectionBar
import app.tablepro.grid.layoutAction
import app.tablepro.grid.rowLayout
import app.tablepro.grid.selectAction
import app.tablepro.model.browse.KeyUiState
import app.tablepro.model.browse.KeyViewModel
import app.tablepro.model.grid.GridModel
import app.tablepro.model.grid.GridSelection
import app.tablepro.model.grid.RowLayout
import app.tablepro.model.grid.RowLayoutViewModel
import java.util.Locale

@Composable
fun KeyScreen(
    name: String,
    place: Place,
    onBack: (() -> Unit)?,
    onOpenRow: (sourceId: String, row: Int) -> Unit,
    viewModel: KeyViewModel,
    layouts: RowLayoutViewModel,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val layout by layouts.chosen.collectAsStateWithLifecycle()
    KeyScreen(
        name = name,
        place = place,
        uiState = uiState,
        layout = rowLayout(layout),
        actions =
            KeyActions(
                onBack = onBack,
                onOpenRow = { row -> uiState.sourceId?.let { onOpenRow(it, row) } },
                onMore = viewModel::readMore,
                onRefresh = viewModel::refresh,
                onChooseLayout = layouts::choose,
            ),
    )
}

/** What a person can do with a key. */
class KeyActions(
    val onBack: (() -> Unit)? = null,
    val onOpenRow: (row: Int) -> Unit = {},
    val onMore: () -> Unit = {},
    val onRefresh: () -> Unit = {},
    val onChooseLayout: (RowLayout) -> Unit = {},
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun KeyScreen(
    name: String,
    place: Place,
    uiState: KeyUiState,
    layout: RowLayout,
    actions: KeyActions,
    modifier: Modifier = Modifier,
) {
    val grid = uiState.grid
    val selection = grid?.selection?.collectAsStateWithLifecycle()?.value ?: GridSelection()
    BackHandler(enabled = selection.isSelecting) { grid?.select { it.clear() } }
    val isLow = isWindowOnItsSide()
    val scrolling = barScrolling()
    val more =
        BarAction(stringResource(R.string.key_more), R.drawable.ic_add, !uiState.isReading, actions.onMore)
            .takeIf { uiState.info?.hasMore == true && grid != null }
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            if (selection.isSelecting && grid != null) {
                SelectionBar(grid)
            } else {
                val refresh =
                    BarAction(
                        stringResource(R.string.objects_refresh),
                        R.drawable.ic_refresh,
                        onClick = actions.onRefresh,
                    )
                PageBar(name, place = place, onBack = actions.onBack, scrolling = scrolling) {
                    BarActions(
                        shown = if (isLow && more != null) 2 else 1,
                        listOfNotNull(
                            more.takeIf { isLow },
                            grid?.let { layoutAction(layout, actions.onChooseLayout) },
                            grid?.let { selectAction(it) },
                            refresh,
                        ),
                    )
                }
            }
        },
        bottomBar = {
            if (!isLow && more != null) {
                BottomAppBar { TextButton(more.onClick, enabled = more.enabled) { Text(more.label) } }
            }
        },
    ) { insets ->
        Column(Modifier.padding(top = insets.calculateTopPadding()).consumeWindowInsets(insets)) {
            KeyContent(uiState, grid, layout, actions, insets.withoutTop())
        }
    }
}

@Composable
private fun KeyContent(
    uiState: KeyUiState,
    grid: GridModel?,
    layout: RowLayout,
    actions: KeyActions,
    insets: PaddingValues,
) {
    val info = uiState.info
    val error = uiState.error
    val whole = Modifier.padding(insets)
    when {
        uiState.isGone -> {
            Placeholder(
                icon = R.drawable.ic_key,
                title = stringResource(R.string.key_gone),
                modifier = whole,
                body = stringResource(R.string.key_gone_body),
            )
        }

        info == null && error != null -> {
            ErrorPlaceholder(stringResource(R.string.key_failed), error, actions.onRefresh, whole)
        }

        info == null -> {
            LoadingPlaceholder(stringResource(R.string.loading), whole)
        }

        grid == null -> {
            Placeholder(
                icon = R.drawable.ic_key,
                title = stringResource(R.string.key_unsupported),
                modifier = whole,
                body = stringResource(R.string.key_unsupported_body, info.typeName),
            )
        }

        else -> {
            if (uiState.isReading && rememberIsLate()) LinearProgressIndicator(Modifier.fillMaxWidth())
            if (error != null) {
                ErrorNotice(
                    stringResource(R.string.key_more_failed),
                    error,
                    actionLabel = stringResource(R.string.retry),
                    onAction = actions.onRefresh,
                )
            }
            KeyFacts(info)
            DataRows(grid, layout, actions.onOpenRow, contentPadding = insets)
        }
    }
}

/** The type, how long it lives and how much is in it. */
@Composable
private fun KeyFacts(info: KeyWindowInfo) {
    val facts =
        listOfNotNull(
            if (info.kind == KeyKindTag.OTHER) info.typeName else stringResource(info.kind.label),
            info.length?.toLong()?.let {
                // A string's length is its bytes.
                if (info.kind == KeyKindTag.STRING) {
                    Formatter.formatShortFileSize(LocalContext.current, it)
                } else {
                    val count = it.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
                    pluralStringResource(R.plurals.key_length, count, it.text())
                }
            },
            when (val ttl = info.ttl) {
                KeyTtlTag.Persistent -> {
                    stringResource(R.string.key_no_expiry)
                }

                is KeyTtlTag.ExpiresIn -> {
                    val locale = LocalConfiguration.current.locales[0]
                    stringResource(R.string.key_expires_in, spanText(ttl.seconds.toLong(), locale))
                }

                KeyTtlTag.Unknown -> {
                    null
                }
            },
            stringResource(R.string.key_cut).takeIf { info.truncated },
        )
    FlowRow(
        Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        facts.forEach {
            Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

/** The two largest units, such as "2 hr, 5 min". */
internal fun spanText(
    seconds: Long,
    locale: Locale,
): String {
    val units =
        listOf(
            MeasureUnit.DAY to seconds / 86_400,
            MeasureUnit.HOUR to seconds / 3_600 % 24,
            MeasureUnit.MINUTE to seconds / 60 % 60,
            MeasureUnit.SECOND to seconds % 60,
        )
    val largest = units.indexOfFirst { it.second > 0 }.takeIf { it >= 0 } ?: units.lastIndex
    val shown = units.drop(largest).take(2).filterIndexed { index, unit -> index == 0 || unit.second > 0 }
    return MeasureFormat
        .getInstance(locale, MeasureFormat.FormatWidth.SHORT)
        .formatMeasures(*shown.map { Measure(it.second, it.first) }.toTypedArray())
}
