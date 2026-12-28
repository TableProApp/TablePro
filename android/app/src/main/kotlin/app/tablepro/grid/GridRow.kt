package app.tablepro.grid

import androidx.compose.foundation.hoverable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Spacer
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.LayoutModifierNode
import androidx.compose.ui.node.ModifierNodeElement
import androidx.compose.ui.node.SemanticsModifierNode
import androidx.compose.ui.platform.InspectorInfo
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CollectionItemInfo
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.SemanticsPropertyReceiver
import androidx.compose.ui.semantics.collectionItemInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.drawText
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import app.tablepro.R
import app.tablepro.model.grid.CellContent
import app.tablepro.model.grid.GridRow
import kotlin.math.roundToInt

/** One row, which draws its cells. They become nodes only for a [hasReader], and only the ones on the screen. */
@Composable
internal fun GridRow(
    row: Int,
    scene: GridScene,
    hasReader: Boolean,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val interactions = remember { MutableInteractionSource() }
    val openLabel = stringResource(R.string.grid_open_row)
    val drawn =
        modifier
            .hoverable(interactions)
            .indication(interactions, ripple())
            .then(GridRowElement(row, scene, openLabel, if (hasReader) null else onOpen))
    if (hasReader) CellNodes(row, scene, openLabel, onOpen, drawn) else Spacer(drawn)
}

@Composable
private fun CellNodes(
    row: Int,
    scene: GridScene,
    openLabel: String,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val layout = scene.layout
    val state = scene.state
    val shown by remember(scene) { derivedStateOf { layout.visible(state.offset) } }
    val places = (if (layout.hasKey) listOf(0) else emptyList()) + shown
    val isSelected = row in scene.selection.rows
    val selectLabel = stringResource(if (isSelected) R.string.grid_deselect_row else R.string.grid_select_row)
    Layout(
        modifier = modifier,
        content = {
            places.forEach { place ->
                key(place) {
                    Spacer(
                        Modifier.semantics {
                            contentDescription = scene.describeCell(row, place)
                            collectionItemInfo = CollectionItemInfo(row, 1, place, 1)
                            if (scene.selection.isSelecting) selected = isSelected
                            onClick(openLabel) {
                                onOpen()
                                true
                            }
                            customActions =
                                listOf(
                                    CustomAccessibilityAction(selectLabel) {
                                        scene.grid.select { it.toggle(row) }
                                        true
                                    },
                                )
                        },
                    )
                }
            }
        },
    ) { cells, constraints ->
        val placed =
            cells.mapIndexed { index, it ->
                it.measure(Constraints.fixed(layout.width(places[index]), constraints.maxHeight))
            }
        layout(constraints.maxWidth, constraints.maxHeight) {
            placed.forEachIndexed { index, cell ->
                val place = places[index]
                val isKey = layout.hasKey && place == 0
                val x = if (isKey) 0 else layout.keyWidth + layout.start(place) - state.offset.roundToInt()
                cell.placeRelative(x, 0, zIndex = if (isKey) 1f else 0f)
            }
        }
    }
}

private data class GridRowElement(
    private val row: Int,
    private val scene: GridScene,
    private val openLabel: String,
    private val onOpen: (() -> Unit)?,
) : ModifierNodeElement<GridRowNode>() {
    override fun create() = GridRowNode(row, scene, openLabel, onOpen)

    override fun update(node: GridRowNode) {
        node.update(row, scene)
        node.openLabel = openLabel
        node.onOpen = onOpen
    }

    override fun InspectorInfo.inspectableProperties() {
        name = "gridRow"
        properties["row"] = row
    }
}

private class GridRowNode(
    private var row: Int,
    private var scene: GridScene,
    var openLabel: String,
    var onOpen: (() -> Unit)?,
) : Modifier.Node(),
    LayoutModifierNode,
    DrawModifierNode,
    SemanticsModifierNode {
    private var cells: GridRow? = null
    private var texts = arrayOfNulls<TextLayoutResult>(scene.layout.columns.size)

    fun update(
        row: Int,
        scene: GridScene,
    ) {
        if (row == this.row && scene === this.scene) return
        this.row = row
        this.scene = scene
        cells = null
        texts = arrayOfNulls(scene.layout.columns.size)
    }

    override fun MeasureScope.measure(
        measurable: Measurable,
        constraints: Constraints,
    ): MeasureResult {
        val size = Constraints.fixed(constraints.maxWidth, scene.style.rowHeight)
        // A row is measured before it comes on the screen, so its text is ready when it does.
        Snapshot.withoutReadObservation {
            read()
            forEachPlace { text(it) }
        }
        val placeable = measurable.measure(size)
        return layout(size.maxWidth, size.maxHeight) { placeable.place(0, 0) }
    }

    override fun ContentDrawScope.draw() {
        read()
        val (layout, style) = scene.layout to scene.style
        val isSelected = row in scene.selection.rows
        val ground = if (isSelected) style.selected else style.ground
        val ink = if (isSelected) style.onSelected else Color.Unspecified
        drawRect(ground)
        drawContent()
        val keyWidth = layout.keyWidth.toFloat()
        val scrolling = fromStart(keyWidth, size.width - keyWidth)
        clipRect(scrolling, 0f, scrolling + size.width - keyWidth, size.height) {
            layout.visible(scene.state.offset).forEach { place ->
                drawCell(place, keyWidth + layout.start(place) - scene.state.offset, ink)
            }
        }
        if (layout.hasKey) {
            drawRect(ground, Offset(fromStart(0f, keyWidth), 0f), Size(keyWidth, size.height))
            drawCell(0, 0f, ink)
            val line = style.hairline.toFloat()
            drawRect(style.line, Offset(fromStart(keyWidth - line, line), 0f), Size(line, size.height))
        }
        drawRect(style.line, Offset(0f, size.height - style.hairline), Size(size.width, style.hairline.toFloat()))
    }

    override fun SemanticsPropertyReceiver.applySemantics() {
        val open = onOpen ?: return
        contentDescription = scene.describeRow(row)
        if (scene.selection.isSelecting) selected = row in scene.selection.rows
        onClick(openLabel) {
            open()
            true
        }
    }

    private fun DrawScope.drawCell(
        place: Int,
        start: Float,
        ink: Color,
    ) {
        val style = scene.style
        val width = scene.layout.width(place).toFloat()
        text(place)?.let { text ->
            val room = width - 2 * style.padding - text.size.width
            // A number is right-aligned in either direction, and anything else begins where the column does.
            val fromLeft =
                if (scene.layout.columns[place]
                        .kind.isNumber || layoutDirection == LayoutDirection.Rtl
                ) {
                    room
                } else {
                    0f
                }
            val left = fromStart(start, width) + style.padding + fromLeft
            drawText(text, ink, Offset(left, (size.height - text.size.height) / 2))
        }
        val current = scene.selection.current
        if (current?.row == row && current.column == scene.layout.columns[place].index) {
            val stroke = if (scene.hasFocus) style.focusStroke else style.hairline.toFloat()
            drawRect(
                color = if (scene.hasFocus) style.current else style.missing,
                topLeft = Offset(fromStart(start, width) + stroke / 2, stroke / 2),
                size = Size(width - stroke, size.height - stroke),
                style = Stroke(stroke),
            )
        }
    }

    private fun DrawScope.fromStart(
        start: Float,
        width: Float,
    ) = if (layoutDirection == LayoutDirection.Rtl) size.width - start - width else start

    private inline fun forEachPlace(use: (Int) -> Unit) {
        if (scene.layout.hasKey) use(0)
        scene.layout.visible(scene.state.offset).forEach(use)
    }

    private fun read() {
        val now = scene.uiState.cells.row(row)
        if (now == cells) return
        cells = now
        texts.fill(null)
    }

    private fun text(place: Int): TextLayoutResult? =
        texts[place] ?: scene.measure(content(place), place).also { texts[place] = it }

    private fun content(place: Int): CellContent? = cells?.cell(scene.layout.columns[place].index)
}
