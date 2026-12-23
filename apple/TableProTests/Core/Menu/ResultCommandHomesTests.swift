//
//  ResultCommandHomesTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProPluginKit
import Testing

// The commands that left the status bar, each reachable from its new home.
@MainActor
struct ResultCommandHomesTests {
    private func topMenu(_ title: String) -> NSMenu? {
        MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: []).bar.items.first { $0.title == title }?.submenu
    }

    private func flatten(_ menu: NSMenu) -> [NSMenuItem] {
        menu.items.flatMap { item -> [NSMenuItem] in
            guard let submenu = item.submenu else { return [item] }
            return [item] + flatten(submenu)
        }
    }

    private func enabled(_ selector: Selector, _ context: MenuValidationContext) -> Bool {
        MainSplitViewController.isEnabled(selector, context: context)
    }

    // MARK: - Menu homes

    @Test("Data holds Count Rows Exactly and Highlight Rules")
    func dataMenuHoldsTheReadoutAndHighlightCommands() throws {
        let data = try #require(topMenu(DataMenuBuilder.title))
        let count = try #require(data.items.first { $0.identifier == MenuItemFactory.identifier(for: .countRowsExactly) })
        #expect(count.action == #selector(MainSplitViewController.countRowsExactly(_:)))
        #expect(count.title == ResultReadoutAction.countExactly.title)

        let highlight = try #require(data.items.first {
            $0.action == #selector(MainSplitViewController.showHighlightRules(_:))
        })
        #expect(highlight.title == String(localized: "Highlight Rules…"))
    }

    @Test("Data holds Review Changes just above Discard Changes, on Shift-Command-P, and Query no longer does")
    func dataMenuHoldsReviewChanges() throws {
        let data = try #require(topMenu(DataMenuBuilder.title))
        let query = try #require(topMenu(String(localized: "Query")))
        let action = #selector(MainSplitViewController.previewSQL(_:))
        let index = try #require(data.items.firstIndex { $0.action == action })
        let review = data.items[index]

        #expect(review.title == String(localized: "Review Changes"))
        #expect(review.keyEquivalent.lowercased() == "p")
        #expect(review.keyEquivalentModifierMask == [.command, .shift])
        #expect(data.items[index + 1].action == #selector(MainSplitViewController.discardChanges(_:)))
        #expect(!query.items.contains { $0.action == action })
    }

    @Test("Query holds Fetch All Rows")
    func queryMenuHoldsFetchAll() throws {
        let query = try #require(topMenu(String(localized: "Query")))
        let item = try #require(query.items.first { $0.identifier == MenuItemFactory.identifier(for: .fetchAllRows) })
        #expect(item.action == #selector(MainSplitViewController.fetchAllRows(_:)))
        #expect(item.title == ResultReadoutAction.fetchAll.title)
    }

    @Test("Query > Results ends with Close Result and Close All Results, and Query holds neither itself")
    func resultsSubmenuHoldsTheCloseCommands() throws {
        let query = try #require(topMenu(String(localized: "Query")))
        let results = try #require(query.items.first { $0.title == String(localized: "Results") }?.submenu)
        #expect(results.items.suffix(2).map(\.title) == [
            String(localized: "Close Result"),
            String(localized: "Close All Results"),
        ])
        #expect(results.items.last?.action == #selector(MainSplitViewController.clearResults(_:)))
        #expect(!query.items.contains { $0.action == #selector(MainSplitViewController.clearResults(_:)) })
    }

    @Test("View holds Show Filter Bar and a Columns submenu filled by its delegate")
    func viewMenuHoldsFiltersAndColumns() throws {
        let view = try #require(topMenu(ViewMenuBuilder.title))
        let filters = try #require(view.items.first { $0.identifier == MenuItemFactory.identifier(for: .toggleFilters) })
        #expect(filters.action == #selector(MainSplitViewController.toggleFilterBar(_:)))

        let columns = try #require(view.items.first { $0.title == ResultColumnsMenuDelegate.title }?.submenu)
        #expect(columns.delegate is ResultColumnsMenuDelegate)
        #expect(columns.items.map { $0.action } == [
            #selector(MainSplitViewController.showAllResultColumns(_:)),
            #selector(MainSplitViewController.hideAllResultColumns(_:)),
            #selector(MainSplitViewController.resetResultColumns(_:)),
        ])
    }

    @Test("The Columns submenu checks each visible column and names it for the toggle")
    func columnsSubmenuListsTheResultsColumns() throws {
        let menu = NSMenu()
        ResultColumnsMenuDelegate.populate(menu, state: ResultColumnMenuState(columns: ["id", "name"], hidden: ["name"]))

        #expect(menu.items.count == 6)
        #expect(menu.items[3].isSeparatorItem)
        let id = menu.items[4]
        let name = menu.items[5]
        #expect(id.title == "id")
        #expect(id.state == .on)
        #expect(name.state == .off)
        #expect(name.representedObject as? String == "name")
        #expect(name.action == ResultColumnsMenuDelegate.toggleAction)
        #expect(name.target == nil)
    }

    @Test("With no result the Columns submenu keeps only its fixed items")
    func columnsSubmenuWithoutAResult() {
        let menu = NSMenu()
        ResultColumnsMenuDelegate.populate(menu, state: nil)
        #expect(menu.items.count == 3)
        #expect(!menu.items.contains { $0.isSeparatorItem })
    }

    // MARK: - Validation

    @Test("Count Rows Exactly and Fetch All Rows follow the readout's offers")
    func readoutCommandsFollowTheOffers() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.countRowsExactly(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.fetchAllRows(_:)), context))

        context.canCountRowsExactly = true
        context.canFetchAllRows = true
        #expect(enabled(#selector(MainSplitViewController.countRowsExactly(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.fetchAllRows(_:)), context))

        context.isConnected = false
        #expect(!enabled(#selector(MainSplitViewController.countRowsExactly(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.fetchAllRows(_:)), context))
    }

    @Test("Fetch All Rows and Highlight Rules dim under a sheet; Count Rows Exactly does not")
    func sheetDimsTheCommandsThatPresentOne() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.canCountRowsExactly = true
        context.canFetchAllRows = true
        context.canPresentHighlightRules = true
        context.isPresentingSheet = true
        #expect(!enabled(#selector(MainSplitViewController.fetchAllRows(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.showHighlightRules(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.countRowsExactly(_:)), context))
    }

    @Test("Review Changes needs a connection and staged work it can show")
    func reviewChangesNeedsStagedWork() {
        let selector = #selector(MainSplitViewController.previewSQL(_:))
        var context = MenuValidationContext()
        context.hasDataPendingChanges = true
        #expect(!enabled(selector, context))
        context.isConnected = true
        #expect(enabled(selector, context))
        context.hasDataPendingChanges = false
        #expect(!enabled(selector, context))
    }

    // Edit > Delete also drops the tables selected in the sidebar; Data > Delete Rows only ever deletes rows.
    @Test("Data > Delete Rows needs selected data grid rows the table lets the user delete")
    func deleteRowsNeedsDeletableGridRows() {
        let delete = #selector(MainSplitViewController.deleteSelectedRows(_:))
        var context = MenuValidationContext()
        context.isConnected = true
        context.canDeleteRows = true
        context.hasTableSelection = true
        context.canDropSelectedTables = true
        #expect(!enabled(delete, context))

        context.hasDataGridRowSelection = true
        #expect(enabled(delete, context))

        context.isReadOnly = true
        #expect(!enabled(delete, context))
        context.isReadOnly = false
        context.canDeleteRows = false
        #expect(!enabled(delete, context))
    }

    @Test("The column commands need a result whose grid lists columns")
    func columnCommandsFollowTheGrid() {
        var context = MenuValidationContext()
        context.isConnected = true
        let toggle = #selector(MainSplitViewController.toggleResultColumn(_:))
        let reset = #selector(MainSplitViewController.resetResultColumns(_:))
        let showAll = #selector(MainSplitViewController.showAllResultColumns(_:))
        let hideAll = #selector(MainSplitViewController.hideAllResultColumns(_:))
        for selector in [toggle, reset, showAll, hideAll] {
            #expect(!enabled(selector, context), "\(NSStringFromSelector(selector)) lit with no grid")
        }

        context.canChooseColumns = true
        #expect(enabled(toggle, context))
        #expect(enabled(reset, context))
        #expect(!enabled(showAll, context), "Show All lit with nothing hidden")
        #expect(!enabled(hideAll, context), "Hide All lit with nothing visible")

        context.hasHiddenColumns = true
        context.hasVisibleColumns = true
        #expect(enabled(showAll, context))
        #expect(enabled(hideAll, context))
    }

    @Test("Opening View > Columns builds the column list once, however many columns it lists")
    func columnsSubmenuBuildsTheCatalogOnce() {
        let builds = ResultFactBuilds()
        let names = (1...200).map { "c\($0)" }
        let delegate = ResultColumnsMenuDelegate {
            builds.columns += 1
            return ResultColumnMenuState(columns: names, hidden: ["c1"])
        }
        let menu = NSMenu()
        menu.delegate = delegate
        delegate.menuNeedsUpdate(menu)

        let validated = menu.items.filter { !$0.isSeparatorItem }.map { item in
            var context = MenuValidationContext()
            MainSplitViewController.addResultCommandFacts(
                to: &context,
                for: item,
                columns: {
                    builds.columns += 1
                    return nil
                },
                readoutActions: { [] }
            )
            return context
        }
        #expect(validated.count == 203)
        #expect(builds.columns == 1)
        #expect(validated.allSatisfy { $0.canChooseColumns && $0.hasHiddenColumns && $0.hasVisibleColumns })
    }

    @Test("Only the result commands pay for the column catalog and the readout")
    func otherItemsSkipTheCatalogAndTheReadout() {
        let builds = ResultFactBuilds()
        func facts(_ selector: Selector) -> MenuValidationContext {
            var context = MenuValidationContext()
            MainSplitViewController.addResultCommandFacts(
                to: &context,
                for: NSMenuItem(title: "", action: selector, keyEquivalent: ""),
                columns: {
                    builds.columns += 1
                    return ResultColumnMenuState(columns: ["id"], hidden: [])
                },
                readoutActions: {
                    builds.readouts += 1
                    return [.fetchAll]
                }
            )
            return context
        }

        _ = facts(#selector(MainSplitViewController.toggleFilterBar(_:)))
        #expect(builds.columns == 0)
        #expect(builds.readouts == 0)

        let fetch = facts(#selector(MainSplitViewController.fetchAllRows(_:)))
        #expect(fetch.canFetchAllRows)
        #expect(!fetch.canCountRowsExactly)
        #expect(builds.readouts == 1)
        #expect(builds.columns == 0)

        let hideAll = facts(#selector(MainSplitViewController.hideAllResultColumns(_:)))
        #expect(hideAll.canChooseColumns)
        #expect(hideAll.hasVisibleColumns)
        #expect(!hideAll.hasHiddenColumns)
        #expect(builds.columns == 1)
    }

    // MARK: - Auto Refresh

    @Test("Data > Auto Refresh says why a running interval waits")
    func autoRefreshSubmenuCarriesThePauseNote() throws {
        let note = try #require(TableAutoRefreshPause.unsavedChanges.help)
        let menu = NSMenu()
        TableAutoRefreshMenuDelegate.populate(menu, current: .fiveSeconds, pauseNote: note)

        let intervals = TableAutoRefreshInterval.allCases.count
        #expect(menu.items.count == intervals + 2)
        #expect(menu.items[intervals].isSeparatorItem)
        let footnote = menu.items[intervals + 1]
        #expect(!footnote.isEnabled)
        #expect(footnote.title.replacingOccurrences(of: "\n", with: " ") == note)
    }

    @Test("An interval that is off, or one with nothing to explain, carries no note")
    func autoRefreshSubmenuWithoutANote() {
        let off = NSMenu()
        TableAutoRefreshMenuDelegate.populate(off, current: .off, pauseNote: "Auto Refresh waits.")
        #expect(off.items.count == TableAutoRefreshInterval.allCases.count)

        let running = NSMenu()
        TableAutoRefreshMenuDelegate.populate(running, current: .tenSeconds, pauseNote: nil)
        #expect(running.items.count == TableAutoRefreshInterval.allCases.count)
    }

    // MARK: - Toolbar

    @Test("The default toolbar carries Filter, which toggles the filter bar")
    func toolbarFilterItem() throws {
        #expect(MainWindowToolbar.defaultItemIdentifiers.contains(MainWindowToolbar.filter))
        let owner = MainWindowToolbar()
        let item = try #require(owner.toolbar(
            owner.managedToolbar,
            itemForItemIdentifier: MainWindowToolbar.filter,
            willBeInsertedIntoToolbar: true
        ))
        #expect(item.label == String(localized: "Filter"))
        #expect(item.action == #selector(MainWindowToolbar.performToggleFilters(_:)))
        #expect(owner.itemIdentifier(forMenuFormAction: item.action) == MainWindowToolbar.filter)
    }

    // MARK: - Highlight Rules sheet

    @Test("Highlight Rules opens as a sheet over the selected tab and refuses over another sheet")
    func highlightRulesOpensAsASheet() {
        let fixture = CoordinatorFixture()
        let tab = fixture.addTab(QueryTab(title: "orders", query: "SELECT 1", tabType: .table, tableName: "orders"))

        fixture.coordinator.activeSheet = .rewind
        fixture.coordinator.presentHighlightRules()
        #expect(fixture.coordinator.activeSheet?.id == ActiveSheet.rewind.id)

        fixture.coordinator.activeSheet = nil
        fixture.coordinator.presentHighlightRules()
        #expect(fixture.coordinator.activeSheet?.id == ActiveSheet.highlightRules(tabId: tab.id).id)
        #expect(ActiveSheet.highlightRules(tabId: tab.id).id == "highlightRules-\(tab.id.uuidString)")
    }

    // MARK: - The coordinator's answers

    private static let rows = TableRows.from(
        queryRows: [[.text("1"), .text("a")]],
        columns: ["id", "name"],
        columnTypes: [.text(rawType: "INTEGER"), .text(rawType: "TEXT")]
    )

    @Test("Data and Query offer what the readout's popover offers for the selected tab")
    func menuOffersMatchTheReadout() {
        let fixture = CoordinatorFixture()
        var tab = QueryTab(title: "orders", query: "SELECT 1", tabType: .table, tableName: "orders")
        tab.pagination = PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        tab.pagination.isApproximateRowCount = true
        fixture.addTab(tab, rows: Self.rows)
        #expect(fixture.coordinator.selectedTabReadoutActions == [.countExactly])
    }

    @Test("View > Columns lists the selected result's columns, and nothing where no grid shows them")
    func columnMenuStateFollowsTheGrid() throws {
        let fixture = CoordinatorFixture()
        let tab = fixture.addTab(
            QueryTab(title: "orders", query: "SELECT 1", tabType: .table, tableName: "orders"),
            rows: Self.rows
        )
        let state = try #require(fixture.coordinator.resultColumnMenuState)
        #expect(state.columns == ["id", "name"])
        #expect(state.hidden.isEmpty)
        #expect(!state.hasHiddenColumns)
        #expect(state.hasVisibleColumns)

        fixture.tabManager.mutate(tabId: tab.id) { $0.display.resultsViewMode = .chart }
        #expect(fixture.coordinator.resultColumnMenuState == nil)
    }
}

@MainActor
private final class ResultFactBuilds {
    var columns = 0
    var readouts = 0
}
