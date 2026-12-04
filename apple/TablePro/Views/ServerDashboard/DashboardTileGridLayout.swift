import SwiftUI

enum DashboardTileGrid {
    static let minimumColumnWidth: CGFloat = 220
    static let rowHeight: CGFloat = 168
    static let spacing: CGFloat = 10

    struct Placement: Equatable {
        let column: Int
        let row: Int
        let columns: Int
        let rows: Int
    }

    // As many columns as `GridItem(.adaptive(minimum: 220))` fits.
    static func columnCount(forWidth width: CGFloat) -> Int {
        guard width.isFinite, width > 0 else { return 1 }
        return max(1, Int(((width + spacing) / (minimumColumnWidth + spacing)).rounded(.down)))
    }

    // Stored order, never back-filling a hole, so reading order, VoiceOver order and Move agree.
    static func placements(of sizes: [DashboardTileSize], columns: Int) -> [Placement] {
        let columns = max(1, columns)
        var occupied: Set<[Int]> = []
        var row = 0
        var column = 0
        var placements: [Placement] = []
        for size in sizes {
            let width = min(size.columns, columns)
            let height = size.rows
            while true {
                if column + width > columns {
                    row += 1
                    column = 0
                    continue
                }
                let cells = (row ..< row + height).flatMap { cellRow in
                    (column ..< column + width).map { [cellRow, $0] }
                }
                if cells.allSatisfy({ !occupied.contains($0) }) {
                    occupied.formUnion(cells)
                    break
                }
                column += 1
            }
            placements.append(Placement(column: column, row: row, columns: width, rows: height))
            column += width
        }
        return placements
    }

    static func height(of placements: [Placement]) -> CGFloat {
        let rows = placements.map { $0.row + $0.rows }.max() ?? 0
        return span(rows, unit: rowHeight)
    }

    static func span(_ count: Int, unit: CGFloat) -> CGFloat {
        guard count > 0 else { return 0 }
        return CGFloat(count) * unit + CGFloat(count - 1) * spacing
    }
}

private struct DashboardTileSizeKey: LayoutValueKey {
    static let defaultValue = DashboardTileSize.small
}

extension View {
    func dashboardTileSize(_ size: DashboardTileSize) -> some View {
        layoutValue(key: DashboardTileSizeKey.self, value: size)
    }
}

// `LazyVGrid` cannot span a column and `Grid` cannot span a row.
struct DashboardTileGridLayout: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = Self.width(proposal)
        let placements = Self.placements(subviews, width: width)
        return CGSize(width: width, height: DashboardTileGrid.height(of: placements))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let columns = DashboardTileGrid.columnCount(forWidth: bounds.width)
        let spacing = DashboardTileGrid.spacing
        let columnWidth = max(0, (bounds.width - CGFloat(columns - 1) * spacing) / CGFloat(columns))
        let placements = DashboardTileGrid.placements(of: subviews.map { $0[DashboardTileSizeKey.self] }, columns: columns)
        for (subview, placement) in zip(subviews, placements) {
            let origin = CGPoint(
                x: bounds.minX + CGFloat(placement.column) * (columnWidth + spacing),
                y: bounds.minY + CGFloat(placement.row) * (DashboardTileGrid.rowHeight + spacing)
            )
            subview.place(
                at: origin,
                anchor: .topLeading,
                proposal: ProposedViewSize(
                    width: DashboardTileGrid.span(placement.columns, unit: columnWidth),
                    height: DashboardTileGrid.span(placement.rows, unit: DashboardTileGrid.rowHeight)
                )
            )
        }
    }

    // An unspecified or unbounded width is asked for an ideal size: one column.
    private static func width(_ proposal: ProposedViewSize) -> CGFloat {
        guard let width = proposal.width, width.isFinite else { return DashboardTileGrid.minimumColumnWidth }
        return width
    }

    private static func placements(_ subviews: Subviews, width: CGFloat) -> [DashboardTileGrid.Placement] {
        DashboardTileGrid.placements(
            of: subviews.map { $0[DashboardTileSizeKey.self] },
            columns: DashboardTileGrid.columnCount(forWidth: width)
        )
    }
}
