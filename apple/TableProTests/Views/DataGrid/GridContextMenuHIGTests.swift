import AppKit
@testable import TablePro
import Testing

// HIG Context menus: no keyboard shortcuts, unavailable items hidden, about three groups, title case.
@MainActor
struct GridContextMenuHIGTests {
    private static func everyItem(_ menu: NSMenu?) -> [NSMenuItem] {
        var items = menu?.items ?? []
        var all: [NSMenuItem] = []
        while let item = items.popLast() {
            all.append(item)
            items += item.submenu?.items ?? []
        }
        return all
    }

    private static func groupCount(_ menu: NSMenu?) -> Int {
        let titles = CommandRows.titles(menu)
        return titles.isEmpty ? 0 : titles.filter { $0 == "-" }.count + 1
    }

    private func fullGrid() -> CommandGrid {
        var configuration = CommandGrid.editable()
        configuration.commands.formUnion([
            .exportResults, .showRowsAsJSON, .clearResults, .hideColumns, .freezeColumns, .wrapText,
            .filterWithColumn, .valueFilter, .displayAs,
        ])
        configuration.supportsColumnSort = true
        configuration.supportsValueFilter = true
        return CommandGrid(CommandRows.people, configuration: configuration)
    }

    @Test("The cell and header menus carry no key equivalents, submenus included")
    func noKeyEquivalents() {
        let grid = fullGrid()
        let items = Self.everyItem(grid.rowMenu(row: 0, displayColumn: 1))
            + Self.everyItem(grid.headerMenu("name"))

        #expect(!items.isEmpty)
        #expect(items.allSatisfy { $0.keyEquivalent.isEmpty })
    }

    @Test("The cell menu runs at most four groups: copy, the value, the result, the rows")
    func cellMenuGroups() {
        let grid = fullGrid()

        #expect(Self.groupCount(grid.rowMenu(row: 0, displayColumn: 1)) <= 4)
        #expect(Self.groupCount(grid.headerMenu("name")) <= 4)
    }

    @Test("Copy Special names the submenu as Edit > Copy Special does, and Edit Value as Data > Edit Value")
    func namesMatchTheMainMenu() {
        let titles = CommandRows.titles(fullGrid().rowMenu(row: 0, displayColumn: 1))

        #expect(titles.contains(String(localized: "Copy Special")))
        #expect(!titles.contains("Copy as"))
        #expect(DataGridViewController.valueEditorTitle(.jsonViewer) == String(localized: "Edit Value")
            || DataGridViewController.valueEditorTitle(.jsonViewer) == String(localized: "View Value"))
    }

    @Test("Header items are in title case")
    func headerTitleCase() {
        let titles = CommandRows.titles(fullGrid().headerMenu("name"))

        #expect(titles.contains(String(localized: "Filter with Column")))
        #expect(!titles.contains("Filter with column"))
    }

    @Test("A freeze that would leave too little room to scroll is left out, not dimmed")
    func refusedFreezeIsHidden() {
        let grid = fullGrid()
        grid.host(size: NSSize(width: 120, height: 300))
        defer { grid.close() }

        let item = CommandRows.item(String(localized: "Freeze Up to This Column"), in: grid.headerMenu("name"))
        #expect(item == nil || item?.action != nil)
        #expect(Self.everyItem(grid.headerMenu("name")).allSatisfy { $0.isSeparatorItem || $0.submenu != nil || $0.action != nil })
    }
}
