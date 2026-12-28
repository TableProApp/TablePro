package app.tablepro.common

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.movableContentWithReceiverOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.IntrinsicMeasurable
import androidx.compose.ui.layout.IntrinsicMeasureScope
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.window.core.layout.WindowSizeClass
import kotlinx.coroutines.launch

/**
 * Options for the page behind it: a sheet, or in a wide window a menu at the control this is called beside. [content]
 * gets what closes it and then does the rest.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun OptionsSheet(
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.(close: (then: () -> Unit) -> Unit) -> Unit,
) {
    val currentContent by rememberUpdatedState(content)
    // Movable, so what is typed stays when the window changes size.
    val options =
        remember {
            movableContentWithReceiverOf<ColumnScope, (() -> Unit) -> Unit> { close -> currentContent(close) }
        }
    if (isWideWindow()) {
        DropdownMenu(expanded = true, onDismissRequest = onClose, modifier) {
            Layout(
                content = {
                    // A sheet has its handle here.
                    Column(Modifier.padding(top = 8.dp)) {
                        options { then ->
                            onClose()
                            then()
                        }
                    }
                },
                modifier = Modifier.width(360.dp).heightIn(max = 480.dp),
                measurePolicy = MenuBody,
            )
        }
        return
    }
    val sheet = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))
    val scope = rememberCoroutineScope()
    ModalBottomSheet(onDismissRequest = onClose, modifier = modifier, sheetState = sheet) {
        options { then ->
            scope.launch { sheet.hide() }.invokeOnCompletion {
                onClose()
                then()
            }
        }
    }
}

/** A menu asks its content for its size before it measures it, which a lazy list can't answer. */
private object MenuBody : MeasurePolicy {
    override fun MeasureScope.measure(
        measurables: List<Measurable>,
        constraints: Constraints,
    ): MeasureResult {
        val body = measurables.single().measure(constraints)
        return layout(body.width, body.height) { body.placeRelative(0, 0) }
    }

    override fun IntrinsicMeasureScope.maxIntrinsicHeight(
        measurables: List<IntrinsicMeasurable>,
        width: Int,
    ): Int = 0
}

@Composable
internal fun SheetTitle(
    text: String,
    modifier: Modifier = Modifier,
) = Text(
    text,
    modifier.padding(horizontal = 24.dp).semantics { heading() },
    style = MaterialTheme.typography.titleLarge,
)
