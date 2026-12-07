import CoreGraphics
@testable import TableProMobile
import TableProModels
import Testing

struct RowGridSortingTests {
    private static func sort(_ columns: (String, Bool)...) -> SortState {
        SortState(columns: columns.map { SortColumn(name: $0.0, ascending: $0.1) })
    }

    private static func pairs(_ state: SortState) -> [String] {
        state.columns.map { "\($0.name) \($0.ascending ? "asc" : "desc")" }
    }

    @Test("A header tap cycles ascending, descending, then no sort")
    func tapCycles() {
        let first = RowGridSorting.tapping("total", in: SortState())
        #expect(Self.pairs(first) == ["total asc"])
        let second = RowGridSorting.tapping("total", in: first)
        #expect(Self.pairs(second) == ["total desc"])
        let third = RowGridSorting.tapping("total", in: second)
        #expect(!third.isSorting)
    }

    @Test("A tap on another header sorts by that column alone")
    func tapReplacesSort() {
        let state = RowGridSorting.tapping("city", in: Self.sort(("total", true), ("id", false)))
        #expect(Self.pairs(state) == ["city asc"])
    }

    @Test("A tap on a column of a multi-column sort keeps that column alone, flipped")
    func tapInMultiSortFlips() {
        let state = RowGridSorting.tapping("id", in: Self.sort(("total", true), ("id", false)))
        #expect(Self.pairs(state) == ["id asc"])
    }

    @Test("Add to Sort appends, and a column already sorting keeps its rank")
    func addingKeepsRank() {
        let appended = RowGridSorting.adding("id", ascending: false, to: Self.sort(("total", true)))
        #expect(Self.pairs(appended) == ["total asc", "id desc"])
        let flipped = RowGridSorting.adding("total", ascending: false, to: appended)
        #expect(Self.pairs(flipped) == ["total desc", "id desc"])
    }

    @Test("Remove from Sort drops only that column")
    func removing() {
        let state = RowGridSorting.removing("total", from: Self.sort(("total", true), ("id", false)))
        #expect(Self.pairs(state) == ["id desc"])
    }

    @Test("The header shows a rank only while more than one column sorts")
    func marks() {
        let single = Self.sort(("total", false))
        #expect(RowGridSorting.mark(for: "total", in: single) == RowGridSorting.Mark(ascending: false, rank: nil))
        #expect(RowGridSorting.mark(for: "id", in: single) == nil)
        let multi = Self.sort(("total", true), ("id", false))
        #expect(RowGridSorting.mark(for: "id", in: multi) == RowGridSorting.Mark(ascending: false, rank: 2))
    }
}

struct RowGridResizeTests {
    private static let metrics = RowGridMetrics(minimumWidth: 72, maximumWidth: 320, horizontalPadding: 12)

    @Test("A dragged width replaces the measured one for that column only")
    func overrideAppliesByName() {
        let layout = RowGridLayout.make(
            columnNames: ["id", "name"], rows: [["1", "Ann"]], keyColumn: 0, metrics: Self.metrics,
            measure: { text, _ in CGFloat(text.count) * 8 }
        )
        let resized = layout.applying(widths: ["name": 200], columnNames: ["id", "name"], metrics: Self.metrics)
        #expect(resized.order == layout.order)
        #expect(resized.widths[0] == layout.widths[0])
        #expect(resized.widths[1] == 200)
    }

    @Test("A dragged width stays between the minimum and three times the measured cap")
    func overrideIsClamped() {
        #expect(RowGridLayout.clampedWidth(10, metrics: Self.metrics) == 72)
        #expect(RowGridLayout.clampedWidth(5_000, metrics: Self.metrics) == 960)
        #expect(RowGridLayout.clampedWidth(150.4, metrics: Self.metrics) == 150)
    }
}
