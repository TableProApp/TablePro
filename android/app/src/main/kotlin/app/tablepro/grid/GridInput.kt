package app.tablepro.grid

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.AwaitPointerEventScope
import androidx.compose.ui.input.pointer.PointerEvent
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerId
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.PointerKeyboardModifiers
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isCtrlPressed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.isShiftPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import app.tablepro.model.grid.GridCell
import app.tablepro.model.grid.GridMove
import app.tablepro.model.grid.moved
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch
import kotlin.math.abs

/** What a finger, a mouse and a keyboard do in a grid. */
@Stable
internal class GridInput(
    private val scene: GridScene,
    private val scope: CoroutineScope,
    private val haptics: HapticFeedback,
    private val onOpenRow: (Int) -> Unit,
    private val onMenu: (GridCell, Offset?) -> Unit,
    private val onCopy: () -> Unit,
    private val takeFocus: () -> Unit,
) {
    /** Where the finger that picks rows is, from the top of the rows. */
    private var dragY by mutableStateOf<Float?>(null)

    private val grid get() = scene.grid
    private val list get() = scene.state.list

    suspend fun PointerInputScope.detectCells() =
        awaitEachGesture {
            val down = awaitFirstDown()
            val pressed = currentEvent
            val cell = cellAt(down.position) ?: return@awaitEachGesture
            if (pressed.buttons.isSecondaryPressed) {
                down.consume()
                takeFocus()
                grid.select { it.moveTo(cell) }
                onMenu(cell, down.position)
                return@awaitEachGesture
            }
            val up =
                if (down.type == PointerType.Mouse) {
                    waitForUpOrCancellation()
                } else {
                    try {
                        withTimeout(viewConfiguration.longPressTimeoutMillis) { waitForUpOrCancellation() }
                    } catch (_: PointerEventTimeoutCancellationException) {
                        pickRows(down.id, cell.row)
                        return@awaitEachGesture
                    }
                }
            if (up != null) {
                up.consume()
                tap(cell, pressed.keyboardModifiers)
            }
        }

    private fun tap(
        cell: GridCell,
        modifiers: PointerKeyboardModifiers,
    ) {
        takeFocus()
        val selection = grid.selection.value
        when {
            modifiers.isShiftPressed -> grid.select { it.extendTo(cell.row) }
            modifiers.isCtrlPressed || selection.isSelecting -> grid.select { it.toggle(cell.row) }
            selection.current == cell -> onOpenRow(cell.row)
            else -> grid.select { it.moveTo(cell) }
        }
    }

    private suspend fun AwaitPointerEventScope.pickRows(
        finger: PointerId,
        row: Int,
    ) {
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        grid.select { it.toggle(row) }
        try {
            while (true) {
                // Before the list sees it, or the list would scroll with the finger.
                val event = awaitPointerEvent(PointerEventPass.Initial)
                val change = event.changes.find { it.id == finger } ?: break
                event.changes.forEach { it.consume() }
                if (!change.pressed) break
                if (abs(change.position.y - (dragY ?: change.previousPosition.y)) > 0f) dragY = change.position.y
            }
        } finally {
            dragY = null
        }
    }

    /** Picks up to the row under the finger, and scrolls while the finger is at an edge. */
    suspend fun followDrag(edge: Float) =
        snapshotFlow { dragY }.filterNotNull().collectLatest { y ->
            val end = list.layoutInfo.viewportEndOffset - list.layoutInfo.afterContentPadding
            val past = if (y < edge) y - edge else (y - (end - edge)).coerceAtLeast(0f)
            do {
                rowAt(y.coerceIn(0f, end - 1f))?.let { row -> grid.select { it.extendTo(row) } }
                withFrameNanos {}
            } while (past != 0f && list.scrollBy(past * EDGE_SPEED) != 0f)
        }

    /** Ctrl and the wheel or two fingers change the text size. Shift turns the wheel sideways. */
    suspend fun PointerInputScope.detectZoomAndWheel() {
        awaitPointerEventScope {
            var pinched = 1f
            while (true) {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                when {
                    event.type == PointerEventType.Scroll && event.keyboardModifiers.isCtrlPressed -> {
                        val steps = event.wheel().let { if (it > 0) -1 else 1 }
                        scene.state.zoomTo(scene.state.textScale + steps * ZOOM_STEP)
                        event.consume()
                    }

                    event.type == PointerEventType.Scroll && event.keyboardModifiers.isShiftPressed -> {
                        scene.state.horizontal.dispatchRawDelta(event.wheel() * WHEEL_STEP.toPx())
                        event.consume()
                    }

                    event.changes.count { it.pressed } > 1 -> {
                        pinched *= event.calculateZoom()
                        if (abs(pinched - 1) > ZOOM_STEP) {
                            scene.state.zoomTo(scene.state.textScale + if (pinched > 1) ZOOM_STEP else -ZOOM_STEP)
                            pinched = 1f
                            event.consume()
                        }
                    }

                    else -> {
                        pinched = 1f
                    }
                }
            }
        }
    }

    /** A key that brings the focus here shows where it is, before the first arrow. */
    fun onKeyboardFocus() {
        if (grid.selection.value.current != null || scene.uiState.rowCount == 0) return
        grid.select { it.moveTo(scene.cellIn(list.firstVisibleItemIndex)) }
    }

    fun onKey(event: KeyEvent): Boolean {
        if (event.type != KeyEventType.KeyDown) return false
        val move = moveOf(event)
        val selection = grid.selection.value
        val current = selection.current
        when {
            move != null -> move(move, extends = event.isShiftPressed && !event.isCtrlPressed)
            event.isCtrlPressed && event.key == Key.C -> onCopy()
            event.isCtrlPressed && event.key == Key.A -> grid.select { it.selectAll(scene.uiState.rowCount) }
            event.key == Key.Spacebar && current != null -> grid.select { it.toggle(current.row) }
            event.isEnter && current != null -> onOpenRow(current.row)
            event.isMenu && current != null -> onMenu(current, null)
            event.key == Key.Escape && selection.isSelecting -> grid.select { it.clear() }
            else -> return false
        }
        return true
    }

    private fun move(
        move: GridMove,
        extends: Boolean,
    ) {
        val page = (list.layoutInfo.viewportSize.height / scene.style.rowHeight - 1).coerceAtLeast(1)
        val columns = scene.layout.columns.map { it.index }
        val next =
            grid.selection.value.current
                .moved(move, columns, scene.uiState.rowCount, page) ?: return
        val picks = extends && move !in SIDEWAYS
        grid.select { if (picks) it.extendTo(next.row) else it.moveTo(next) }
        scope.launch { scene.state.reveal(next, scene.layout) }
    }

    private fun moveOf(event: KeyEvent): GridMove? =
        when (event.key) {
            Key.DirectionUp -> GridMove.Up

            Key.DirectionDown -> GridMove.Down

            // Left is left whichever way the language reads.
            Key.DirectionLeft -> if (scene.isRtl) GridMove.End else GridMove.Start

            Key.DirectionRight -> if (scene.isRtl) GridMove.Start else GridMove.End

            Key.PageUp -> GridMove.PageUp

            Key.PageDown -> GridMove.PageDown

            Key.MoveHome -> if (event.isCtrlPressed) GridMove.Top else GridMove.RowStart

            Key.MoveEnd -> if (event.isCtrlPressed) GridMove.Bottom else GridMove.RowEnd

            else -> null
        }

    private fun PointerInputScope.cellAt(position: Offset): GridCell? {
        val row = rowAt(position.y) ?: return null
        val x = if (scene.isRtl) size.width - position.x else position.x
        val place = scene.layout.placeAt(x, scene.state.offset) ?: return scene.cellIn(row)
        return GridCell(row, scene.layout.columns[place].index)
    }

    private fun rowAt(y: Float): Int? =
        list.layoutInfo.visibleItemsInfo
            .find { y >= it.offset && y < it.offset + it.size }
            ?.index

    private fun PointerEvent.wheel() = changes.sumOf { (it.scrollDelta.y + it.scrollDelta.x).toDouble() }.toFloat()

    private fun PointerEvent.consume() = changes.forEach { it.consume() }

    private companion object {
        val SIDEWAYS = setOf(GridMove.Start, GridMove.End, GridMove.RowStart, GridMove.RowEnd)
        val WHEEL_STEP = 64.dp
        const val ZOOM_STEP = 0.1f
        const val EDGE_SPEED = 0.25f
    }
}

private val KeyEvent.isEnter get() = key == Key.Enter || key == Key.NumPadEnter

private val KeyEvent.isMenu get() = key == Key.Menu || (isShiftPressed && key == Key.F10)

internal fun Modifier.gridCells(input: GridInput) = pointerInput(input) { with(input) { detectCells() } }

internal fun Modifier.gridZoom(input: GridInput) = pointerInput(input) { with(input) { detectZoomAndWheel() } }
