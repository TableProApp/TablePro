import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct SidebarNavigatorBarTests {
    private static let sidebarMinimum = MainSplitViewController.sidebarMinThickness
    private static let rowInset: CGFloat = 10

    @Test("Four symbol segments, Objects to Search, one selected at a time")
    func shape() {
        let bar = SidebarNavigatorBar()

        #expect(bar.segmentCount == 4)
        #expect(bar.trackingMode == .selectOne)
        #expect(bar.segmentDistribution == .fillEqually)
        for (index, navigator) in SidebarNavigator.allCases.enumerated() {
            #expect(bar.image(forSegment: index) != nil, "\(navigator) has no symbol on this system")
            #expect(bar.label(forSegment: index)?.isEmpty ?? true)
            #expect(bar.toolTip(forSegment: index) == navigator.helpTag)
        }
        #expect(SidebarNavigator.allCases.map { $0.title } == [
            String(localized: "Tables and Views"), String(localized: "Queries"),
            String(localized: "History"), String(localized: "Search"),
        ])
    }

    @Test("macOS 27 draws it as small tabs, earlier releases as a regular control")
    func tabsRoleOnMacOS27() {
        let bar = SidebarNavigatorBar()
        #if SDK_MACOS_27
        if #available(macOS 27.0, *) {
            #expect(bar.role == .tabs)
            #expect(bar.controlSize == .small)
            return
        }
        #endif
        #expect(bar.controlSize == .regular)
        if #available(macOS 26.0, *) {
            #expect(bar.selectedSegmentBezelColor == .unemphasizedSelectedContentBackgroundColor)
        }
    }

    // A symbol segment has no label, so VoiceOver reads the image's description.
    @Test("The bar and each segment name themselves for assistive clients")
    func segmentsAreNamed() {
        let bar = SidebarNavigatorBar()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 120),
            styleMask: [.titled],
            backing: .buffered,
            defer: true
        )
        window.contentView?.addSubview(bar)
        bar.frame = NSRect(x: Self.rowInset, y: 40, width: Self.sidebarMinimum - 2 * Self.rowInset, height: 24)
        defer { bar.removeFromSuperview() }

        var labels: [String] = []
        func collect(_ element: Any, depth: Int) {
            guard depth < 4, let object = element as? NSObject else { return }
            if (object.value(forKey: "accessibilityRole") as? String) == NSAccessibility.Role.radioButton.rawValue,
               let label = object.value(forKey: "accessibilityLabel") as? String {
                labels.append(label)
            }
            for child in (object.value(forKey: "accessibilityChildren") as? [Any]) ?? [] {
                collect(child, depth: depth + 1)
            }
        }
        collect(bar, depth: 0)

        #expect(labels == SidebarNavigator.allCases.map { $0.title })
        #expect(bar.accessibilityLabel() == "Navigators")
        // Under the tabs role the cell is the element VoiceOver reads.
        #expect(bar.cell?.accessibilityLabel() == "Navigators")
    }

    @Test("The selected navigator reads back, and nil selects nothing")
    func selectionRoundTrips() {
        let bar = SidebarNavigatorBar()

        bar.selectedNavigator = .history
        #expect(bar.selectedSegment == 2)
        #expect(bar.selectedNavigator == .history)

        bar.selectedNavigator = nil
        #expect(bar.selectedSegment == -1)
        #expect(bar.selectedNavigator == nil)

        bar.selectedNavigator = .objects
        #expect(bar.selectedNavigator == .objects)
    }

    @Test("The bar fits the sidebar at its minimum width")
    func fitsAtTheSidebarMinimum() throws {
        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        container.view.layoutSubtreeIfNeeded()
        let bar = try #require(container.view.subviews.compactMap { $0 as? SidebarNavigatorBar }.first)

        #expect(bar.frame.width >= bar.intrinsicContentSize.width)
        #expect(bar.frame.minX >= Self.rowInset - 0.5)
        #expect(bar.frame.maxX <= Self.sidebarMinimum - Self.rowInset + 0.5)
    }

    @Test("The bar follows the sidebar state in both directions")
    func selectionFollowsTheState() async throws {
        let connectionId = UUID()
        defer { SharedSidebarState.removeConnection(connectionId) }
        let state = SharedSidebarState.forConnection(connectionId)
        state.selectedNavigator = .objects

        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        var chosen: [SidebarNavigator] = []
        container.onNavigatorSelection = { chosen.append($0) }

        container.updateSidebarState(state)
        #expect(container.selectedNavigator == .objects)
        #expect(container.isNavigatorBarEnabled)

        state.selectedNavigator = .queries
        #expect(await Self.waitFor { container.selectedNavigator == .queries })

        let bar = try #require(container.view.subviews.compactMap { $0 as? SidebarNavigatorBar }.first)
        bar.selectedNavigator = .search
        bar.sendAction(bar.action, to: bar.target)
        #expect(chosen == [.search])

        container.updateSidebarState(nil)
        #expect(container.selectedNavigator == nil)
        #expect(!container.isNavigatorBarEnabled)
    }

    // Measured on macOS 27, a click on the segment already selected sends the action again.
    @Test("Pressing the selected segment again does nothing")
    func reselectingIsNotForwarded() throws {
        let connectionId = UUID()
        defer { SharedSidebarState.removeConnection(connectionId) }
        let state = SharedSidebarState.forConnection(connectionId)
        state.selectedNavigator = .queries

        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        var chosen: [SidebarNavigator] = []
        container.onNavigatorSelection = { chosen.append($0) }
        container.updateSidebarState(state)
        defer { container.updateSidebarState(nil) }

        let bar = try #require(container.view.subviews.compactMap { $0 as? SidebarNavigatorBar }.first)
        #expect(bar.selectedNavigator == .queries)
        bar.sendAction(bar.action, to: bar.target)
        #expect(chosen.isEmpty)
    }

    @Test("History and Search hide the bottom filter bar; Queries keeps it with its own placeholder")
    func filterBarFollowsTheNavigator() async throws {
        let connectionId = UUID()
        defer { SharedSidebarState.removeConnection(connectionId) }
        let state = SharedSidebarState.forConnection(connectionId)
        state.selectedNavigator = .objects

        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        container.updateSidebarState(state)
        defer { container.updateSidebarState(nil) }
        #expect(!container.isFilterBarHidden)

        state.selectedNavigator = .history
        #expect(await Self.waitFor { container.isFilterBarHidden })

        state.selectedNavigator = .queries
        #expect(await Self.waitFor { !container.isFilterBarHidden })
        let field = try #require(container.view.firstDescendant(of: NSSearchField.self))
        #expect(field.placeholderString == String(localized: "Filter Queries"))

        state.selectedNavigator = .search
        #expect(await Self.waitFor { container.isFilterBarHidden })
    }

    private final class QueriesHandler: FavoritesOutlineKeyHandling {
        var selectedFilePath: FavoriteFilePath? { nil }
        var selectedShareCommand: FavoritesMenuCommand? { nil }
        func command(for action: SavedQueryAction) -> FavoritesMenuCommand? { nil }
        func performPrimaryAction() {}
        func performDelete() {}
        func selectFirstMatch() -> Bool { false }
        func performMenuCommand(_ command: FavoritesMenuCommand) {}
        func fillActionsMenu(_ menu: NSMenu) {
            menu.addItem(NSMenuItem(title: "Selected Query", action: nil, keyEquivalent: ""))
        }
    }

    private static func pullDowns(in view: NSView) -> [SidebarPullDownButton] {
        view.subviews.flatMap { ($0 as? SidebarPullDownButton).map { [$0] } ?? pullDowns(in: $0) }
    }

    // The label item at index 0 is the button's own.
    private static func actionTitles(in container: SidebarContainerViewController) throws -> [String] {
        let button = try #require(pullDowns(in: container.view).first { $0.accessibilityIdentifier() == "sidebar-actions" })
        #expect(!button.isHidden)
        let menu = try #require(button.menu)
        button.menuNeedsUpdate(menu)
        return menu.items.dropFirst().map { $0.title }
    }

    @Test("Actions stands for tables with View Options, and for queries with the list's own commands")
    func actionsFollowTheNavigator() async throws {
        let connectionId = UUID()
        defer { SharedSidebarState.removeConnection(connectionId) }
        let state = SharedSidebarState.forConnection(connectionId)
        state.selectedNavigator = .objects

        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        container.updateSidebarState(state)
        defer { container.updateSidebarState(nil) }
        #expect(try Self.actionTitles(in: container).contains(String(localized: "Show Comments")))

        let handler = QueriesHandler()
        let list = FavoritesNSOutlineView()
        list.favoritesCoordinator = handler
        let pane = NSViewController()
        pane.view = list
        container.show(pane)
        state.selectedNavigator = .queries
        let field = try #require(container.view.firstDescendant(of: NSSearchField.self))
        #expect(await Self.waitFor { field.placeholderString == String(localized: "Filter Queries") })
        #expect(try Self.actionTitles(in: container) == ["Selected Query"])
        withExtendedLifetime(handler) {}
    }

    // The list holds tables, so a word typed here is read as a table name, not a value in the rows.
    @Test("The table list's field says it filters tables, with or without a connection")
    func objectsFieldNamesWhatItFilters() async throws {
        let connectionId = UUID()
        defer { SharedSidebarState.removeConnection(connectionId) }
        let state = SharedSidebarState.forConnection(connectionId)
        state.selectedNavigator = .objects

        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        let field = try #require(container.view.firstDescendant(of: NSSearchField.self))
        #expect(field.placeholderString == String(localized: "Filter Tables"))
        #expect(field.accessibilityLabel() == String(localized: "Filter Tables"))

        container.updateSidebarState(state)
        defer { container.updateSidebarState(nil) }
        #expect(field.placeholderString == String(localized: "Filter Tables"))
        #expect(field.accessibilityLabel() == String(localized: "Filter Tables"))
    }

    @Test("Each segment's help tag starts with a verb and says more than its name")
    func helpTagsAreVerbFirst() {
        for navigator in SidebarNavigator.allCases {
            let first = navigator.helpTag.split(separator: " ").first.map(String.init)
            #expect(["Show", "Find"].contains(first), "\(navigator) help tag: \(navigator.helpTag)")
            #expect(navigator.helpTag != navigator.title)
        }
    }

    @Test("Each navigator filters its own text")
    func eachNavigatorKeepsItsFilterText() async throws {
        let connectionId = UUID()
        defer { SharedSidebarState.removeConnection(connectionId) }
        let state = SharedSidebarState.forConnection(connectionId)
        state.selectedNavigator = .objects
        state.searchText = "orders"
        state.queriesSearchText = "monthly"

        let container = SidebarContainerViewController()
        container.view.frame = NSRect(x: 0, y: 0, width: Self.sidebarMinimum, height: 600)
        container.updateSidebarState(state)
        defer { container.updateSidebarState(nil) }
        #expect(container.filterText == "orders")

        state.selectedNavigator = .queries
        #expect(await Self.waitFor { container.filterText == "monthly" })
    }

    // The state reaches the bar through a main-actor job, so the test gives the main thread back rather than spin it.
    private static func waitFor(_ condition: () -> Bool) async -> Bool {
        let met: Void? = try? await waitUntil { condition() }
        return met != nil
    }
}
