import AppKit
import SwiftUI
import TableProTheme

struct DashboardTileView: View {
    struct Actions {
        let setSize: (DashboardTileSize) -> Void
        let setInterval: (DashboardTileInterval) -> Void
        let moveEarlier: () -> Void
        let moveLater: () -> Void
        let remove: () -> Void
        let dropTile: (UUID) -> Bool
    }

    let tile: DashboardTile
    let title: String
    let state: DashboardTileBoard.TileState
    let canMoveEarlier: Bool
    let canMoveLater: Bool
    // In one column the tile before this one sits above it, not to its left.
    let isSingleColumn: Bool
    let actions: Actions

    @State private var isDropTarget = false

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 6) {
                header
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                footer
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        .overlay {
            if isDropTarget {
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(Color.accentColor, lineWidth: 2)
            }
        }
        .contextMenu { menuItems(hidingUnavailable: true) }
        .dropDestination(for: DashboardTileTransfer.self) { items, _ in
            guard let id = items.first?.tileId, id != tile.id else { return false }
            return actions.dropTile(id)
        } isTargeted: { targeted in
            isDropTarget = targeted
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("server-dashboard-tile")
    }

    // The drag handle is the title row alone: a drag on a chart moves its selection, not the tile.
    private var header: some View {
        HStack(spacing: 6) {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .lineLimit(1)
                .truncationMode(.tail)
                .help(title)
            Spacer(minLength: 4)
            if state.isRunning {
                ProgressView()
                    .controlSize(.mini)
            }
            Menu {
                menuItems(hidingUnavailable: false)
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.button)
            .buttonStyle(.borderless)
            .menuIndicator(.hidden)
            .fixedSize()
            .help(String(localized: "Tile Options"))
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "Tile Options"))
        }
        .contentShape(Rectangle())
        .draggable(DashboardTileTransfer(tileId: tile.id))
    }

    @ViewBuilder
    private var content: some View {
        if let refusal = state.refusal {
            Label {
                Text(refusal)
                    .fixedSize(horizontal: false, vertical: true)
            } icon: {
                Image(systemName: "hand.raised")
            }
            .font(.callout)
            .foregroundStyle(.secondary)
        } else if let display = state.display {
            DashboardTileContentView(display: display)
        } else if let error = state.error {
            errorLabel(error, lineLimit: 5)
        } else {
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private var footer: some View {
        if state.refusal == nil, state.display != nil, let error = state.error {
            errorLabel(error, lineLimit: 1)
        } else if tile.interval != .dashboard {
            Text(tile.interval.displayLabel)
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
    }

    private func errorLabel(_ message: String, lineLimit: Int) -> some View {
        Label {
            RevealedTextView(message)
                .lineLimit(lineLimit)
                .foregroundStyle(.secondary)
        } icon: {
            Image(systemName: NoticeSeverity.error.symbolName)
                .foregroundStyle(NoticeSeverity.error.tint)
                .accessibilityHidden(true)
        }
        .font(.caption)
        .help(RevealedText(message).plainText)
    }

    // A context menu leaves out what cannot run; the Tile Options pull-down dims it (HIG, Context menus).
    @ViewBuilder
    private func menuItems(hidingUnavailable: Bool) -> some View {
        Picker(String(localized: "Size"), selection: Binding(
            get: { tile.size },
            set: { actions.setSize($0) }
        )) {
            ForEach(DashboardTileSize.allCases) { size in
                Text(size.displayLabel).tag(size)
            }
        }
        Picker(String(localized: "Refresh"), selection: Binding(
            get: { tile.interval },
            set: { actions.setInterval($0) }
        )) {
            ForEach(DashboardTileInterval.allCases) { interval in
                Text(interval.displayLabel).tag(interval)
            }
        }
        let showsEarlier = canMoveEarlier || !hidingUnavailable
        let showsLater = canMoveLater || !hidingUnavailable
        if showsEarlier || showsLater {
            Divider()
            if showsEarlier {
                Button(isSingleColumn ? String(localized: "Move Up") : String(localized: "Move Left"), action: actions.moveEarlier)
                    .disabled(!canMoveEarlier)
            }
            if showsLater {
                Button(isSingleColumn ? String(localized: "Move Down") : String(localized: "Move Right"), action: actions.moveLater)
                    .disabled(!canMoveLater)
            }
        }
        Divider()
        Button(String(localized: "Remove from Dashboard"), action: actions.remove)
    }
}

private struct DashboardTileContentView: View {
    let display: DashboardTileDisplay

    var body: some View {
        switch display {
        case .value(let value):
            Text(verbatim: value)
                .font(.system(.largeTitle, design: .rounded).weight(.semibold))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.4)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        case .table(let table):
            if table.rows.isEmpty {
                Text("No rows")
                    .foregroundStyle(.secondary)
            } else {
                DashboardTileTableView(table: table)
            }
        case .lineChart(let projection, let isTruncated):
            VStack(alignment: .leading, spacing: 2) {
                ResultChartCanvas(
                    projection: projection,
                    chartType: .line,
                    showsLegend: false,
                    accessibilityIdentifier: "server-dashboard-tile-chart"
                )
                let notices = Self.chartNotices(projection, isTruncated: isTruncated)
                if !notices.isEmpty {
                    Text(verbatim: notices.joined(separator: ", "))
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .help(notices.joined(separator: "\n"))
                }
            }
        }
    }

    private static func chartNotices(_ projection: ResultChartProjection, isTruncated: Bool) -> [String] {
        let fetched = isTruncated
            ? [String(format: String(localized: "First %@ rows only"), DashboardTileTable.rowCap.formatted())]
            : []
        return fetched + ResultChartOptions.notices(for: projection)
    }
}

// The rows that fit the tile, with no vertical scroll of its own: the tiles already scroll vertically (HIG, Scroll views).
private struct DashboardTileTableView: View {
    let table: DashboardTileTable

    @State private var fit = DashboardTileTableFit(scrollerHeight: DashboardTileTableView.legacyScrollerHeight)

    var body: some View {
        let shown = fit.rowCount(kept: table.rows.count, isComplete: table.isComplete) ?? table.rows.count
        VStack(alignment: .leading, spacing: DashboardTileTableFit.noticeSpacing) {
            ScrollView(.horizontal) {
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: DashboardTileTableFit.rowSpacing) {
                    GridRow {
                        ForEach(Array(table.columns.enumerated()), id: \.offset) { _, column in
                            Text(verbatim: column)
                                .fontWeight(.semibold)
                                .themeForeground(.gridHeaderText, native: HierarchicalShapeStyle.secondary)
                        }
                    }
                    ForEach(Array(table.rows.prefix(shown).enumerated()), id: \.offset) { _, row in
                        GridRow {
                            ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                                Text(verbatim: cell)
                                    .monospacedDigit()
                                    .themeForeground(.gridText, native: HierarchicalShapeStyle.primary)
                            }
                        }
                    }
                }
                .font(.caption)
                .lineLimit(1)
                .textSelection(.enabled)
                .padding(DashboardTileTableFit.padding)
            }
            .themeBackground(.gridBackground, native: Color.clear, in: RoundedRectangle(cornerRadius: 4))
            notice(shown: shown)
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { fit.height = $0 }
        .background(alignment: .topLeading) { lineProbes }
        .clipped()
        .onReceive(NotificationCenter.default.publisher(for: NSScroller.preferredScrollerStyleDidChangeNotification)) { _ in
            fit.scrollerHeight = Self.legacyScrollerHeight
        }
    }

    @ViewBuilder
    private func notice(shown: Int) -> some View {
        if table.isTruncated {
            Text(String(
                format: String(localized: "%1$@ of more than %2$@ rows"),
                shown.formatted(),
                table.totalRowCount.formatted()
            ))
            .font(.caption2)
            .foregroundStyle(.secondary)
        } else if shown < table.totalRowCount {
            Text("\(shown) of ^[\(table.totalRowCount) row](inflect: true)")
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
    }

    // Measured apart from the table: an empty column name draws a shorter header than a row.
    private var lineProbes: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(verbatim: "0")
                .font(.caption)
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize()
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { fit.lineHeight = $0 }
            Text(verbatim: "0")
                .font(.caption2)
                .lineLimit(1)
                .fixedSize()
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { fit.noticeHeight = $0 }
        }
        .hidden()
        .accessibilityHidden(true)
    }

    // A legacy horizontal scroller adds its height to the scroll view once the columns overflow. Held back whether or
    // not they do: the rows shown set the column widths, so reserving it only on overflow flips between two counts.
    private static var legacyScrollerHeight: CGFloat {
        NSScroller.preferredScrollerStyle == .legacy
            ? NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
            : 0
    }
}

struct DashboardTileTableFit: Equatable {
    static let padding: CGFloat = 4
    static let rowSpacing: CGFloat = 2
    static let noticeSpacing: CGFloat = 4

    var height: CGFloat = 0
    var lineHeight: CGFloat = 0
    var noticeHeight: CGFloat = 0
    var scrollerHeight: CGFloat = 0

    // nil until the table area and a line are measured.
    func rowCount(kept: Int, isComplete: Bool) -> Int? {
        guard height > 0, lineHeight > 0 else { return nil }
        let space = height - scrollerHeight
        if isComplete, rows(fitting: space) >= kept {
            return kept
        }
        return min(kept, max(1, rows(fitting: space - noticeHeight - Self.noticeSpacing)))
    }

    private func rows(fitting space: CGFloat) -> Int {
        let header = 2 * Self.padding + lineHeight
        // Half a point of slack, so a row that fits exactly is not lost to rounding.
        let count = (space - header + 0.5) / (lineHeight + Self.rowSpacing)
        return max(0, Int(count.rounded(.down)))
    }
}
