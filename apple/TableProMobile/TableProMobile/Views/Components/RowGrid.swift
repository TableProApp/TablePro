import SwiftUI
import TableProModels
import UIKit

nonisolated struct RowGridMetrics: Equatable, Sendable {
    var minimumWidth: CGFloat
    var maximumWidth: CGFloat
    var horizontalPadding: CGFloat
}

nonisolated struct RowGridLayout: Equatable, Sendable {
    static let sampledRowCount = 50
    // Past this many characters even the narrowest glyphs overflow the widest column.
    static let maximumMeasuredCharacters = 128

    let order: [Int]
    let widths: [CGFloat]

    var totalWidth: CGFloat { widths.reduce(0, +) }

    static func make(
        columnNames: [String],
        rows: some Collection<[String?]>,
        keyColumn: Int?,
        metrics: RowGridMetrics,
        measure: (_ text: String, _ isHeader: Bool) -> CGFloat
    ) -> RowGridLayout {
        let order = displayOrder(columnCount: columnNames.count, keyColumn: keyColumn)
        let sample = rows.prefix(sampledRowCount)
        let widestText = metrics.maximumWidth - metrics.horizontalPadding * 2
        let widths = order.map { column in
            var widest = measure(measuredText(columnNames[column]), true)
            for row in sample where widest < widestText {
                let value = row.indices.contains(column) ? row[column] : nil
                widest = max(widest, measure(measuredText(value ?? "NULL"), false))
            }
            let width = widest.rounded(.up) + metrics.horizontalPadding * 2
            return min(max(width, metrics.minimumWidth), metrics.maximumWidth)
        }
        return RowGridLayout(order: order, widths: widths)
    }

    // A key column wider than this share of the screen would leave no room to scroll the others past it.
    static let keyColumnViewportShare: CGFloat = 0.4

    func limitingKeyColumn(toViewportWidth viewportWidth: CGFloat) -> RowGridLayout {
        let limit = (viewportWidth * Self.keyColumnViewportShare).rounded(.down)
        guard let keyWidth = widths.first, limit > 0, keyWidth > limit else { return self }
        return RowGridLayout(order: order, widths: [limit] + widths.dropFirst())
    }

    // A width the person dragged wins over the measured one, within the same bounds a drag is held to.
    func applying(widths overrides: [String: CGFloat], columnNames: [String], metrics: RowGridMetrics) -> RowGridLayout {
        guard !overrides.isEmpty else { return self }
        let resized = order.indices.map { position in
            let column = order[position]
            guard columnNames.indices.contains(column), let width = overrides[columnNames[column]] else {
                return widths[position]
            }
            return Self.clampedWidth(width, metrics: metrics)
        }
        return RowGridLayout(order: order, widths: resized)
    }

    static func clampedWidth(_ width: CGFloat, metrics: RowGridMetrics) -> CGFloat {
        min(max(width.rounded(), metrics.minimumWidth), metrics.maximumWidth * resizedWidthFactor)
    }

    // A dragged column may grow past the measured cap, so a long value can be read whole.
    static let resizedWidthFactor: CGFloat = 3

    static func displayOrder(columnCount: Int, keyColumn: Int?) -> [Int] {
        let columns = Array(0..<columnCount)
        guard let keyColumn, columns.contains(keyColumn) else { return columns }
        return [keyColumn] + columns.filter { $0 != keyColumn }
    }

    // A cell shows one line, and a value that continues past it ends in an ellipsis.
    static func measuredText(_ text: String) -> String {
        var end = text.startIndex
        var count = 0
        while end < text.endIndex, count < maximumMeasuredCharacters, !text[end].isNewline {
            text.formIndex(after: &end)
            count += 1
        }
        let measured = String(text[..<end])
        return end < text.endIndex ? measured + "…" : measured
    }
}

struct RowGridTextMeasure {
    let cellFont: UIFont
    let headerFont: UIFont

    init(dynamicTypeSize: DynamicTypeSize) {
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(dynamicTypeSize))
        cellFont = UIFont.preferredFont(forTextStyle: .subheadline, compatibleWith: traits)
        headerFont = UIFont.systemFont(ofSize: cellFont.pointSize, weight: .semibold)
    }

    func width(of text: String, isHeader: Bool) -> CGFloat {
        (text as NSString).size(withAttributes: [.font: isHeader ? headerFont : cellFont]).width
    }
}

nonisolated struct RowGridViewport: Equatable, Sendable {
    let width: CGFloat
    let leadingInset: CGFloat
}

// Tapping a header sorts by that column alone, as the Mac grid's header does; the header's menu adds a column to the
// sort, so a multi-column sort never comes from a stray tap.
nonisolated enum RowGridSorting {
    struct Mark: Equatable, Sendable {
        let ascending: Bool
        // One-based, and only while more than one column sorts.
        let rank: Int?
    }

    static func mark(for column: String, in sort: SortState) -> Mark? {
        guard let index = sort.columns.firstIndex(where: { $0.name == column }) else { return nil }
        return Mark(ascending: sort.columns[index].ascending, rank: sort.columns.count > 1 ? index + 1 : nil)
    }

    static func tapping(_ column: String, in sort: SortState) -> SortState {
        guard let index = sort.columns.firstIndex(where: { $0.name == column }) else {
            return SortState(columns: [SortColumn(name: column, ascending: true)])
        }
        let current = sort.columns[index]
        guard sort.columns.count == 1 else {
            return SortState(columns: [SortColumn(name: column, ascending: !current.ascending)])
        }
        return current.ascending ? SortState(columns: [SortColumn(name: column, ascending: false)]) : SortState()
    }

    static func sorting(_ column: String, ascending: Bool, in sort: SortState) -> SortState {
        SortState(columns: [SortColumn(name: column, ascending: ascending)])
    }

    // Kept in place when the column already sorts, so its rank does not move.
    static func adding(_ column: String, ascending: Bool, to sort: SortState) -> SortState {
        var columns = sort.columns
        let entry = SortColumn(name: column, ascending: ascending)
        if let index = columns.firstIndex(where: { $0.name == column }) {
            columns[index] = entry
        } else {
            columns.append(entry)
        }
        return SortState(columns: columns)
    }

    static func removing(_ column: String, from sort: SortState) -> SortState {
        SortState(columns: sort.columns.filter { $0.name != column })
    }
}

struct RowGridSort {
    let state: SortState
    let change: (SortState) -> Void
}

struct RowGrid<Line: View, CellMenu: View, RowPreview: View>: View {
    let columns: [ColumnInfo]
    let window: RowWindow
    let keyColumn: Int?
    // Nil outside Select mode; then no selection column is drawn.
    var selectedRows: Set<Int>?
    // The row shown beside the grid.
    var openRow: Int?
    // Nil where the rows cannot be sorted again, as a query's result.
    var sort: RowGridSort?
    // Counted from the first row of the table or the result, so the second page does not start at row 1 again.
    let firstRowNumber: Int
    @Binding var columnWidths: [String: CGFloat]
    @ViewBuilder let cellMenu: (_ row: Int, _ column: Int) -> CellMenu
    @ViewBuilder let rowPreview: (_ row: Int) -> RowPreview
    @ViewBuilder let row: (_ index: Int, _ line: RowGridLine<CellMenu, RowPreview>) -> Line

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.displayScale) private var displayScale
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOverEnabled
    @Environment(\.accessibilitySwitchControlEnabled) private var switchControlEnabled
    @ScaledMetric(relativeTo: .subheadline) private var minimumWidth: CGFloat = 72
    @ScaledMetric(relativeTo: .subheadline) private var maximumWidth: CGFloat = 320
    @ScaledMetric(relativeTo: .subheadline) private var horizontalPadding: CGFloat = 12
    @ScaledMetric(relativeTo: .subheadline) private var verticalPadding: CGFloat = 10
    @ScaledMetric(relativeTo: .subheadline) private var selectionColumnWidth: CGFloat = 44
    @State private var computedLayout: (key: LayoutKey, layout: RowGridLayout)?
    @State private var viewport = RowGridViewport(width: 0, leadingInset: 0)
    @State private var resizing: (column: String, startWidth: CGFloat)?

    private var rows: [Row] { window.rows }

    // Only for those who move from cell to cell: a wide table would otherwise carry every cell twice.
    private var offersCellElements: Bool { voiceOverEnabled || switchControlEnabled }

    private var layoutKey: LayoutKey {
        LayoutKey(
            columnNames: columns.map(\.name),
            sampleIdentity: window.headIdentity(count: RowGridLayout.sampledRowCount),
            sample: rows.prefix(RowGridLayout.sampledRowCount),
            keyColumn: keyColumn,
            dynamicTypeSize: dynamicTypeSize,
            metrics: metrics
        )
    }

    private var style: RowGridLineStyle {
        RowGridLineStyle(
            horizontalPadding: horizontalPadding,
            verticalPadding: verticalPadding,
            hairline: HairlineThickness.points(forDisplayScale: displayScale),
            pinnedInset: viewport.leadingInset,
            selectionWidth: selectedRows == nil ? 0 : selectionColumnWidth
        )
    }

    private var metrics: RowGridMetrics {
        RowGridMetrics(minimumWidth: minimumWidth, maximumWidth: maximumWidth, horizontalPadding: horizontalPadding)
    }

    var body: some View {
        let key = layoutKey
        let layout = currentLayout(for: key)
            .applying(widths: columnWidths, columnNames: key.columnNames, metrics: metrics)
            .limitingKeyColumn(toViewportWidth: viewport.width)
        let selectionWidth = selectedRows == nil ? 0 : selectionColumnWidth
        ScrollView([.horizontal, .vertical]) {
            grid(layout, width: max(layout.totalWidth + selectionWidth, viewport.width))
        }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .defaultScrollAnchor(.topLeading, for: .alignment)
        .buttonStyle(.plain)
        // Changes only on a resize or an inset change, so scrolling runs no body pass. The container is the
        // visible width; the insets are where the scroll view reaches under a sidebar or into the safe area.
        .onScrollGeometryChange(for: RowGridViewport.self) { geometry in
            RowGridViewport(width: geometry.containerSize.width, leadingInset: geometry.contentInsets.leading)
        } action: { _, newViewport in
            viewport = newViewport
        }
        // Reads only the key: the closure's other captures belong to the previous body.
        .onChange(of: key, initial: true) { _, key in
            computedLayout = (key, Self.makeLayout(key))
        }
    }

    // Until onChange stores the layout for these inputs, it is measured here, so no pass draws an empty grid.
    private func currentLayout(for key: LayoutKey) -> RowGridLayout {
        if let computedLayout, computedLayout.key == key { return computedLayout.layout }
        return Self.makeLayout(key)
    }

    private static func makeLayout(_ key: LayoutKey) -> RowGridLayout {
        let measure = RowGridTextMeasure(dynamicTypeSize: key.dynamicTypeSize)
        return RowGridLayout.make(
            columnNames: key.columnNames,
            rows: key.sample.map { $0.displayValues() },
            keyColumn: key.keyColumn,
            metrics: key.metrics,
            measure: measure.width(of:isHeader:)
        )
    }

    private func grid(_ layout: RowGridLayout, width: CGFloat) -> some View {
        let style = style
        let keyWidth = (layout.widths.first ?? width) + style.selectionWidth
        return LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
            Section {
                // Indices of the same array the closure reads, so a result that shrank cannot put one out of range.
                ForEach(rows.indices, id: \.self) { index in
                    let values = rows[index].displayValues()
                    row(index, RowGridLine(
                        columns: columns, values: values, rowNumber: firstRowNumber + index,
                        layout: layout, width: width, style: style,
                        isSelected: selectedRows.map { $0.contains(index) },
                        isOpen: index == openRow,
                        menu: { column in cellMenu(index, column) },
                        preview: { rowPreview(index) }
                    ))
                    // The row is read first, then its cells.
                    .accessibilitySortPriority(2)
                    // A touch finds the first element read there, so the row covers its key alone and leaves the cells to touch.
                    .contentShape(.accessibility, RowGridLeadingShape(width: offersCellElements ? keyWidth : width))
                    // Beside the row and not inside it: a button makes one element of everything in its label.
                    .overlay(alignment: .topLeading) {
                        if offersCellElements {
                            RowGridCellElements(
                                columns: columns, cells: rows[index].cells, values: values, layout: layout, style: style,
                                offersCommands: selectedRows == nil
                            )
                        }
                    }
                    .accessibilityElement(children: .contain)
                }
            } header: {
                header(layout, width: width, style: style)
            }
        }
        .frame(width: width, alignment: .leading)
    }

    private func header(_ layout: RowGridLayout, width: CGFloat, style: RowGridLineStyle) -> some View {
        HStack(spacing: 0) {
            ForEach(layout.order.indices, id: \.self) { position in
                HStack(spacing: 0) {
                    if position == 0, style.selectionWidth > 0 {
                        Color.clear.frame(width: style.selectionWidth)
                    }
                    headerCell(column: columns[layout.order[position]].name, width: layout.widths[position], style: style)
                }
                .modifier(RowGridCell(isPinned: position == 0, style: style, background: Color(.systemBackground)))
            }
        }
        .frame(width: width, alignment: .leading)
        .background(Color(.systemBackground))
        .overlay(alignment: .bottom) {
            Rectangle().fill(Color(.separator)).frame(height: style.hairline)
        }
    }

    @ViewBuilder
    private func headerCell(column name: String, width: CGFloat, style: RowGridLineStyle) -> some View {
        let mark = sort.flatMap { RowGridSorting.mark(for: name, in: $0.state) }
        let title = HStack(spacing: 4) {
            Text(verbatim: name)
                .lineLimit(1)
            if let mark {
                Image(systemName: mark.ascending ? "chevron.up" : "chevron.down")
                    .imageScale(.small)
                if let rank = mark.rank {
                    Text(verbatim: "\(rank)")
                        .monospacedDigit()
                }
            }
        }
        .font(.subheadline)
        .fontWeight(.semibold)
        .foregroundStyle(mark == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
        .padding(.horizontal, style.horizontalPadding)
        .padding(.vertical, style.verticalPadding)
        .frame(width: width, alignment: .leading)

        Group {
            if let sort {
                Button {
                    sort.change(RowGridSorting.tapping(name, in: sort.state))
                } label: {
                    title.contentShape(.rect)
                }
                .hoverEffect()
                .contextMenu { headerMenu(column: name, sort: sort) }
            } else {
                title
                    .modifier(RowGridMenu(isEnabled: columnWidths[name] != nil) { resetWidthButton(column: name) })
            }
        }
        .overlay(alignment: .trailing) { resizeHandle(column: name, width: width) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: name))
        .accessibilityValue(sortDescription(mark))
        .accessibilityAddTraits(sort == nil ? .isHeader : [.isHeader, .isButton])
        .accessibilityAdjustableAction { direction in
            let step: CGFloat = direction == .increment ? 24 : -24
            columnWidths[name] = RowGridLayout.clampedWidth(width + step, metrics: metrics)
        }
    }

    @ViewBuilder
    private func headerMenu(column name: String, sort: RowGridSort) -> some View {
        Button("Sort Ascending", systemImage: "chevron.up") {
            sort.change(RowGridSorting.sorting(name, ascending: true, in: sort.state))
        }
        Button("Sort Descending", systemImage: "chevron.down") {
            sort.change(RowGridSorting.sorting(name, ascending: false, in: sort.state))
        }
        if sort.state.isSorting, !sort.state.columns.contains(where: { $0.name == name }) {
            Menu("Add to Sort", systemImage: "plus") {
                Button("Ascending") { sort.change(RowGridSorting.adding(name, ascending: true, to: sort.state)) }
                Button("Descending") { sort.change(RowGridSorting.adding(name, ascending: false, to: sort.state)) }
            }
        }
        if sort.state.columns.contains(where: { $0.name == name }) {
            Button("Remove from Sort", systemImage: "minus") {
                sort.change(RowGridSorting.removing(name, from: sort.state))
            }
        }
        resetWidthButton(column: name)
    }

    @ViewBuilder
    private func resetWidthButton(column name: String) -> some View {
        if columnWidths[name] != nil {
            Divider()
            Button("Fit Column Width", systemImage: "arrow.left.and.right") {
                columnWidths[name] = nil
            }
        }
    }

    // Wider than its hairline, so a finger finds the column edge; the drag starts from the width on screen.
    private func resizeHandle(column name: String, width: CGFloat) -> some View {
        Color.clear
            .frame(width: 22)
            .contentShape(.rect)
            .offset(x: 11)
            .highPriorityGesture(
                DragGesture(minimumDistance: 2, coordinateSpace: .global)
                    .onChanged { value in
                        if resizing?.column != name {
                            resizing = (name, width)
                        }
                        let start = resizing?.startWidth ?? width
                        columnWidths[name] = RowGridLayout.clampedWidth(start + value.translation.width, metrics: metrics)
                    }
                    .onEnded { _ in resizing = nil }
            )
            .accessibilityHidden(true)
    }

    private func sortDescription(_ mark: RowGridSorting.Mark?) -> Text {
        guard let mark else { return Text(verbatim: "") }
        let direction = mark.ascending ? String(localized: "Sorted ascending") : String(localized: "Sorted descending")
        guard let rank = mark.rank else { return Text(verbatim: direction) }
        return Text(verbatim: String(format: String(localized: "%1$@, sort key %2$d"), direction, rank))
    }

    // The sample rows are compared by where they sit in the window, so a body pass reads none of their text.
    private struct LayoutKey: Equatable {
        let columnNames: [String]
        let sampleIdentity: RowWindow.HeadIdentity
        let sample: ArraySlice<Row>
        let keyColumn: Int?
        let dynamicTypeSize: DynamicTypeSize
        let metrics: RowGridMetrics

        static func == (lhs: LayoutKey, rhs: LayoutKey) -> Bool {
            lhs.columnNames == rhs.columnNames && lhs.sampleIdentity == rhs.sampleIdentity
                && lhs.keyColumn == rhs.keyColumn && lhs.dynamicTypeSize == rhs.dynamicTypeSize
                && lhs.metrics == rhs.metrics
        }
    }
}

struct RowGridLineStyle {
    let horizontalPadding: CGFloat
    let verticalPadding: CGFloat
    let hairline: CGFloat
    let pinnedInset: CGFloat
    let selectionWidth: CGFloat
}

// Mixed rather than see-through: a pinned cell in it covers the columns scrolled under it.
// In the device space, as the perceptual one leaves a selected row almost black in Dark Mode.
let selectedRowFill = Color(.systemBackground).mix(with: .accentColor, by: 0.3, in: .device)

// A cell's own commands, the same in its menu and in its accessibility actions.
enum RowGridCellCommands {
    @ViewBuilder
    static func buttons(columns: [ColumnInfo], cells: [Cell], column: Int) -> some View {
        if cells.indices.contains(column), case .text(let value) = cells[column] {
            Button("Copy Value", systemImage: "doc.on.doc") {
                ClipboardExporter.copyToClipboard(value)
            }
        }
        if columns.indices.contains(column) {
            Button("Copy Column Name", systemImage: "textformat") {
                ClipboardExporter.copyToClipboard(columns[column].name)
            }
        }
    }
}

nonisolated private struct RowGridLeadingShape: Shape {
    let width: CGFloat

    func path(in rect: CGRect) -> Path {
        Path(CGRect(x: rect.minX, y: rect.minY, width: min(width, rect.width), height: rect.height))
    }
}

// Draws nothing and takes no touch, so a tap still reaches the row under it.
private struct RowGridCellElements: View {
    let columns: [ColumnInfo]
    let cells: [Cell]
    let values: [String?]
    let layout: RowGridLayout
    let style: RowGridLineStyle
    // In Select mode the cells offer no menu, so no actions either.
    let offersCommands: Bool

    var body: some View {
        HStack(spacing: 0) {
            ForEach(layout.order.indices, id: \.self) { position in
                let column = layout.order[position]
                let isPinned = position == 0
                Color.clear
                    .frame(width: layout.widths[position] + (isPinned ? style.selectionWidth : 0))
                    .accessibilityElement()
                    .accessibilityLabel(Text(verbatim: columns.indices.contains(column) ? columns[column].name : ""))
                    .accessibilityValue(Text(verbatim: (values.indices.contains(column) ? values[column] : nil) ?? "NULL"))
                    .accessibilityActions {
                        if offersCommands {
                            RowGridCellCommands.buttons(columns: columns, cells: cells, column: column)
                        }
                    }
                    // Ahead of the cells scrolled under it, so a touch on the key reads the key.
                    .accessibilitySortPriority(isPinned ? 1 : 0)
                    .modifier(RowGridPin(isPinned: isPinned, inset: style.pinnedInset))
            }
        }
    }
}

struct RowGridLine<CellMenu: View, RowPreview: View>: View {
    let columns: [ColumnInfo]
    let values: [String?]
    let rowNumber: Int
    let layout: RowGridLayout
    let width: CGFloat
    let style: RowGridLineStyle
    // Nil outside Select mode.
    let isSelected: Bool?
    // Shown beside the grid, and drawn as a picked row is.
    let isOpen: Bool
    // The cell's own menu, so Copy Value names the value under the finger or the pointer.
    let menu: (_ column: Int) -> CellMenu
    let preview: () -> RowPreview

    private var isHighlighted: Bool { isSelected == true || isOpen }

    // Opaque, so the pinned cells still cover the columns scrolled under them.
    private var background: Color {
        isHighlighted ? selectedRowFill : Color(.systemBackground)
    }

    var body: some View {
        HStack(spacing: 0) {
            ForEach(layout.order.indices, id: \.self) { position in
                HStack(spacing: 0) {
                    if position == 0, let isSelected {
                        selectionMark(isSelected)
                    }
                    cell(value(at: layout.order[position]))
                        .frame(width: layout.widths[position], alignment: .leading)
                        .contentShape(.rect)
                        // In Select mode a long press belongs to the selection, so the cells offer no menu.
                        .modifier(RowGridCellMenu(isEnabled: isSelected == nil, preview: preview) {
                            menu(layout.order[position])
                        })
                }
                .modifier(RowGridCell(isPinned: position == 0, style: style, background: background))
            }
        }
        .frame(width: width, alignment: .leading)
        .background(isHighlighted ? selectedRowFill : Color.clear)
        .overlay(alignment: .bottom) {
            Rectangle().fill(Color(.separator)).frame(height: style.hairline)
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: accessibilityText))
    }

    private func value(at column: Int) -> String? {
        values.indices.contains(column) ? values[column] : nil
    }

    private func selectionMark(_ isSelected: Bool) -> some View {
        Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
            .imageScale(.large)
            .foregroundStyle(isSelected ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
            .frame(width: style.selectionWidth)
    }

    // The key and the row number. The other values are read from the cells.
    private var accessibilityText: String {
        guard let key = layout.order.first, columns.indices.contains(key) else { return String(rowNumber) }
        return RowKey.accessibilityLabel(column: columns[key].name, value: value(at: key), rowNumber: rowNumber)
    }

    private func cell(_ value: String?) -> some View {
        Group {
            if let value {
                Text(verbatim: value)
            } else {
                Text(verbatim: "NULL")
                    .foregroundStyle(.secondary)
            }
        }
        .font(.subheadline)
        .lineLimit(1)
        .padding(.horizontal, style.horizontalPadding)
        .padding(.vertical, style.verticalPadding)
    }
}

private struct RowGridMenu<MenuItems: View>: ViewModifier {
    let isEnabled: Bool
    @ViewBuilder let items: () -> MenuItems

    func body(content: Content) -> some View {
        if isEnabled {
            content.contextMenu { items() }
        } else {
            content
        }
    }
}

private struct RowGridCellMenu<MenuItems: View, Preview: View>: ViewModifier {
    let isEnabled: Bool
    let preview: () -> Preview
    @ViewBuilder let items: () -> MenuItems

    func body(content: Content) -> some View {
        if isEnabled {
            content.contextMenu { items() } preview: { preview() }
        } else {
            content
        }
    }
}

private struct RowGridCell: ViewModifier {
    let isPinned: Bool
    let style: RowGridLineStyle
    let background: Color

    func body(content: Content) -> some View {
        if isPinned {
            content
                // Reaches over the leading inset, so cells scrolled past the key never show beside it.
                .background(background.padding(.leading, -style.pinnedInset))
                .overlay(alignment: .trailing) {
                    Rectangle().fill(Color(.separator)).frame(width: style.hairline)
                }
                .modifier(RowGridPin(isPinned: true, inset: style.pinnedInset))
        } else {
            content
        }
    }
}

private struct RowGridPin: ViewModifier {
    let isPinned: Bool
    let inset: CGFloat

    func body(content: Content) -> some View {
        if isPinned {
            let inset = inset
            // Offset in the render pass, so a sideways scroll moves no state and rebuilds no row.
            content
                .visualEffect { content, proxy in
                    content.offset(x: max(0, -proxy.frame(in: .scrollView).minX))
                }
                .zIndex(1)
        } else {
            content
        }
    }
}
