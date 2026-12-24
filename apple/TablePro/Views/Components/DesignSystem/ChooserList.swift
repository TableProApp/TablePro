import SwiftUI

struct ChooserSection<Item: Identifiable>: Identifiable {
    let id: String
    let title: String?
    let items: [Item]
}

// The result list of a floating chooser: Open Quickly, Jump to Column and the recent tab switcher.
// A system list draws the selection, its inactive state and Increase Contrast; the chooser's field keeps
// the keyboard and moves the selection.
struct ChooserList<Item: Identifiable, Row: View, Menu: View>: View {
    let sections: [ChooserSection<Item>]
    @Binding var selection: Item.ID?
    let accessibilityLabel: String
    // Bumped by the owner for each new search, so a refilter of the same search keeps a mouse scroll.
    var search = 0
    var visibleRows = ChooserMetrics.maximumVisibleRows
    var onCommit: ((Item) -> Void)?
    @ViewBuilder let row: (Item) -> Row
    @ViewBuilder let menu: (Item) -> Menu

    private struct RevealTarget: Equatable {
        let selection: Item.ID?
        let search: Int
    }

    var body: some View {
        ScrollViewReader { proxy in
            List(selection: $selection) {
                ForEach(sections) { section in
                    if let title = section.title {
                        Section(title) { rows(section.items) }
                    } else {
                        rows(section.items)
                    }
                }
            }
            .listStyle(.inset)
            .accessibilityLabel(accessibilityLabel)
            // The list fills the chooser's glass, as a list fills a glass sidebar.
            .splitItemGlassBackground()
            // The field owns the keyboard for the chooser's whole life; a click selects without taking it.
            .focusable(false)
            .contextMenu(forSelectionType: Item.ID.self) { ids in
                if let item = item(in: ids) {
                    menu(item)
                }
            } primaryAction: { ids in
                if let item = item(in: ids) {
                    onCommit?(item)
                }
            }
            .frame(height: ChooserMetrics.height(
                rows: sections.reduce(0) { $0 + $1.items.count },
                headers: sections.filter { $0.title != nil && !$0.items.isEmpty }.count,
                visibleRows: visibleRows
            ))
            .onAppear { reveal(selection, in: proxy) }
            .onValueChange(of: RevealTarget(selection: selection, search: search)) { _, target in
                reveal(target.selection, in: proxy)
            }
        }
    }

    // Symbols take the row's text color, as in a menu; rows run without separators, as in a sidebar.
    private func rows(_ items: [Item]) -> some View {
        ForEach(items) { item in
            row(item)
                .listItemTint(.monochrome)
                .listRowSeparator(.hidden)
        }
    }

    private func item(in ids: Set<Item.ID>) -> Item? {
        guard ids.count == 1, let id = ids.first else { return nil }
        for section in sections {
            if let item = section.items.first(where: { $0.id == id }) {
                return item
            }
        }
        return nil
    }

    private func reveal(_ id: Item.ID?, in proxy: ScrollViewProxy) {
        guard let id else { return }
        proxy.scrollTo(id)
    }
}

extension ChooserList where Menu == EmptyView {
    init(
        sections: [ChooserSection<Item>],
        selection: Binding<Item.ID?>,
        accessibilityLabel: String,
        search: Int = 0,
        visibleRows: Int = ChooserMetrics.maximumVisibleRows,
        onCommit: ((Item) -> Void)? = nil,
        @ViewBuilder row: @escaping (Item) -> Row
    ) {
        self.init(
            sections: sections,
            selection: selection,
            accessibilityLabel: accessibilityLabel,
            search: search,
            visibleRows: visibleRows,
            onCommit: onCommit,
            row: row,
            menu: { _ in EmptyView() }
        )
    }
}

// A floating panel has no height of its own to fill, so its list is sized by the rows it shows.
enum ChooserMetrics {
    static let maximumVisibleRows = 10
    // Measured on macOS 27: an inset list row of body text, and a section header row.
    static let rowHeight: CGFloat = 24
    static let headerHeight: CGFloat = 28
    static let verticalInset: CGFloat = 10

    static func height(rows: Int, headers: Int, visibleRows: Int) -> CGFloat {
        let natural = CGFloat(rows) * rowHeight + CGFloat(headers) * headerHeight
        let cap = CGFloat(visibleRows) * rowHeight
        return min(natural, cap) + verticalInset * 2
    }
}
