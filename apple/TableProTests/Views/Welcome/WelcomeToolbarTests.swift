import AppKit
import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProPluginKit
import TableProSyncTransport
import TableProTestSupport
import Testing

@MainActor
private final class RecordingOutline: WelcomeOutlineControlling {
    var focusRequests: [Bool] = []
    var onFocus: (() -> Void)?
    var outlineUndoManager: UndoManager? { nil }
    func beginRename(_ row: LibraryRowID) {}
    func focusList(selectFirstRow: Bool) {
        focusRequests.append(selectFirstRow)
        onFocus?()
    }
}

@MainActor
struct WelcomeToolbarTests {
    private let fixture: WelcomeLibraryFixture
    private let window: NSWindow
    private let controller: WelcomeToolbarController

    init() throws {
        fixture = try WelcomeLibraryFixture()
        window = WelcomeWindowController.makeWelcomeWindow()
        controller = WelcomeToolbarController(viewModel: fixture.viewModel)
        controller.install(in: window)
    }

    private func item(_ identifier: NSToolbarItem.Identifier) throws -> NSToolbarItem {
        try #require(window.toolbar?.items.first { $0.itemIdentifier == identifier })
    }

    private func menu(_ identifier: NSToolbarItem.Identifier) throws -> NSMenu {
        let menu = try #require((try item(identifier) as? NSMenuToolbarItem)?.menu)
        controller.menuNeedsUpdate(menu)
        return menu
    }

    private func choose(_ title: String, in menu: NSMenu) throws {
        let index = menu.indexOfItem(withTitle: title)
        try #require(index >= 0, "\(menu.title) has no \(title)")
        menu.performActionForItem(at: index)
    }

    @Test("The window's toolbar is AppKit's own, fixed at Icon Only")
    func toolbarIsFixedAtIconOnly() throws {
        let toolbar = try #require(window.toolbar)
        #expect(toolbar.identifier == WelcomeToolbarController.toolbarIdentifier)
        #expect(toolbar.delegate === controller)
        #expect(window.toolbarStyle == .unified)
        #expect(toolbar.displayMode == .iconOnly)
        #expect(!toolbar.allowsUserCustomization)
        #expect(!toolbar.autosavesConfiguration)
        if #available(macOS 15.0, *) {
            #expect(!toolbar.allowsDisplayModeCustomization)
        }
    }

    @Test("The project pop-up leads the list pane, and Tags, Sort By and Actions sit beside the search field")
    func itemsKeepTheirPlaces() throws {
        let identifiers = try #require(window.toolbar).items.map { $0.itemIdentifier }
        #expect(identifiers == [
            .sidebarTrackingSeparator, .welcomeProject, .flexibleSpace, .welcomeTags, .welcomeSort, .welcomeActions,
            .welcomeSearch,
        ])
    }

    @Test("The project pop-up shows the scope in force and follows a switch made elsewhere")
    func projectPopUpFollowsTheScope() throws {
        let item = try item(.welcomeProject)
        #expect(item.label == "Project")
        let button = try #require(item.view as? NSPopUpButton)
        #expect(button.accessibilityIdentifier() == "welcome-project-switcher")
        #expect(button.titleOfSelectedItem == "All Connections")
        #expect(button.itemTitles == ["All Connections", "", "New Project…", "Manage Projects…"])

        let acme = try fixture.projects.createProject(name: "Acme")
        fixture.scope.setActiveProject(acme.id)
        fixture.viewModel.loadConnections()

        #expect(button.titleOfSelectedItem == "Acme")
        #expect(button.itemTitles == ["All Connections", "Acme", "", "New Project…", "Manage Projects…"])
    }

    @Test("Each item names itself, which is what VoiceOver and UI tests read")
    func itemsNameThemselves() throws {
        let tags = try #require(try item(.welcomeTags) as? NSMenuToolbarItem)
        #expect(tags.label == "Tags")
        #expect(tags.showsIndicator)
        let sort = try #require(try item(.welcomeSort) as? NSMenuToolbarItem)
        #expect(sort.label == "Sort By")
        #expect(sort.showsIndicator)
        let actions = try #require(try item(.welcomeActions) as? NSMenuToolbarItem)
        #expect(actions.label == "Actions")
        #expect(actions.showsIndicator)
        let search = try #require(try item(.welcomeSearch) as? NSSearchToolbarItem)
        #expect(search.searchField.placeholderString == "Search Connections")
        #expect(search.searchField.accessibilityIdentifier() == "welcome-toolbar-search")
    }

    @Test("Sort By lists the four orders and marks the one in force")
    func sortMenuSorts() throws {
        let items = try menu(.welcomeSort).items
        // AppKit's pull-down owns item 0 as its title, action included, so only its missing value says it is no option.
        #expect(items.first?.representedObject == nil)
        #expect(items.dropFirst().map { $0.title } == ["Manual", "Name", "Database Type", "Last Connected"])

        try choose("Name", in: try menu(.welcomeSort))

        #expect(fixture.viewModel.sortMode == .name)
        let reopened = try menu(.welcomeSort)
        #expect(reopened.item(withTitle: "Name")?.state == .on)
        #expect(reopened.item(withTitle: "Manual")?.state == .off)
    }

    @Test("Actions holds the selected connection's commands, and creating when nothing is selected")
    func actionsFollowTheSelection() throws {
        fixture.viewModel.selection = []
        #expect(try menu(.welcomeActions).items.dropFirst().first?.title == "New Connection…")

        let alpha = try #require(fixture.viewModel.connectionsById.values.first { $0.name == "Alpha" })
        fixture.viewModel.selection = [.connection(alpha.id, section: .connections)]
        let actions = try menu(.welcomeActions)
        for title in ["Connect", "Edit…", "Duplicate", "Share", "Move to Group", "Delete…"] {
            #expect(actions.item(withTitle: title) != nil, "Actions has no \(title)")
        }
        #expect(!actions.items.contains { !$0.keyEquivalent.isEmpty })
    }

    @Test("Tags lists only the tags a connection carries")
    func tagsMenuListsUsedTags() throws {
        let titles = try menu(.welcomeTags).items.dropFirst().filter { !$0.isSeparatorItem }.map { $0.title }
        #expect(titles == ["prod", "eu-west"])
    }

    @Test("Two tags add Match and Clear Filters, and fill the Tags glyph and say so")
    func tagsMenuFiltersByTag() throws {
        #expect(controller.tagsSymbol == WelcomeToolbarController.tagsSymbol(isActive: false))

        try choose("prod", in: try menu(.welcomeTags))
        try choose("eu-west", in: try menu(.welcomeTags))

        #expect(fixture.viewModel.tagFilterIds == [fixture.prod.id, fixture.euWest.id])
        #expect(controller.tagsSymbol == WelcomeToolbarController.tagsSymbol(isActive: true))
        #expect(try item(.welcomeTags).image?.accessibilityDescription == "Tags, Filtered")
        let tags = try menu(.welcomeTags)
        #expect(tags.item(withTitle: "prod")?.state == .on)
        #expect(tags.item(withTitle: "Any Selected Tag")?.state == .on)

        try choose("All Selected Tags", in: tags)
        #expect(fixture.viewModel.tagMatch == .all)

        try choose("Clear Filters", in: try menu(.welcomeTags))
        #expect(fixture.viewModel.tagFilterIds.isEmpty)
        #expect(controller.tagsSymbol == WelcomeToolbarController.tagsSymbol(isActive: false))
        #expect(try item(.welcomeTags).image?.accessibilityDescription == "Tags")
    }

    @Test("Typing sets the query, and a query the model clears empties the field")
    func searchFieldFollowsTheQuery() throws {
        let field = try #require(try item(.welcomeSearch) as? NSSearchToolbarItem).searchField
        field.stringValue = "alp"
        field.sendAction(field.action, to: field.target)
        #expect(fixture.viewModel.searchText == "alp")

        fixture.viewModel.searchText = ""

        #expect(field.stringValue.isEmpty)
    }

    @Test("Return in the search field hands the keyboard to the list, first row selected")
    func returnFocusesTheList() throws {
        let outline = RecordingOutline()
        fixture.viewModel.outlineController = outline
        let field = try #require(try item(.welcomeSearch) as? NSSearchToolbarItem).searchField

        #expect(controller.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.insertNewline(_:))))
        #expect(!controller.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.moveDown(_:))))

        #expect(outline.focusRequests == [true])
    }

    @Test("Return acts on everything typed, even while the search debounce is still pending")
    func returnActsOnTheWholeQuery() throws {
        let viewModel = fixture.viewModel
        let outline = RecordingOutline()
        viewModel.outlineController = outline
        var namesAtFocus: [String] = []
        outline.onFocus = {
            namesAtFocus = viewModel.outline.connectionIds(in: .connections).compactMap { viewModel.connectionsById[$0]?.name }
        }
        let field = try #require(try item(.welcomeSearch) as? NSSearchToolbarItem).searchField

        // "g" rebuilds at once and keeps Beta (PostgreSQL) and Gamma; "ga" waits for the debounce.
        viewModel.searchText = "g"
        viewModel.searchText = "ga"
        #expect(controller.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.insertNewline(_:))))

        #expect(namesAtFocus == ["Gamma"])
    }
}

@MainActor
struct WelcomeOutlineFocusTests {
    private let fixture: WelcomeLibraryFixture

    init() throws {
        fixture = try WelcomeLibraryFixture()
    }

    @Test("Picking the first row reads the current outline, not the one SwiftUI has yet to hand over")
    func focusPicksFromTheCurrentOutline() throws {
        let viewModel = fixture.viewModel
        let outlineView = WelcomeNSOutlineView()
        let window = makeWindow(hosting: outlineView)
        defer { window.orderOut(nil) }
        let coordinator = attach(outlineView: outlineView, to: viewModel)
        let beta = try #require(viewModel.connections.first { $0.name == "Beta" })

        // Only Beta's name holds a "b"; the outline view still lists all three until a revision reaches it.
        viewModel.searchText = "b"
        viewModel.submitSearch()

        #expect(coordinator.selectedRows() == [.connection(beta.id, section: .connections)])
        #expect(window.firstResponder === outlineView)
    }

    @Test("Return in a search picks the matching connection, not its group or a row selected before the search")
    func submittedSearchPicksTheConnection() throws {
        let viewModel = fixture.viewModel
        let group = ConnectionGroup(name: "Production")
        try viewModel.groupStorage.addGroup(group)
        viewModel.loadConnections()
        let beta = try #require(viewModel.connections.first { $0.name == "Beta" })
        viewModel.moveConnections([beta.id], toGroup: group.id, before: nil, undoManager: nil)
        let outlineView = WelcomeNSOutlineView()
        let window = makeWindow(hosting: outlineView)
        defer { window.orderOut(nil) }
        let coordinator = attach(outlineView: outlineView, to: viewModel)
        outlineView.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        #expect(coordinator.selectedRows() == [.group(group.id)])

        viewModel.searchText = "beta"
        viewModel.submitSearch()

        #expect(coordinator.selectedRows() == [.connection(beta.id, section: .connections)])

        outlineView.collapseItem(outlineView.item(atRow: 0))
        #expect(coordinator.selectedRows() != [.connection(beta.id, section: .connections)])
        viewModel.submitSearch()

        #expect(coordinator.selectedRows() == [.connection(beta.id, section: .connections)])
    }

    @Test("Return in a search that finds only an empty group picks the group")
    func submittedSearchPicksAnEmptyGroup() throws {
        let viewModel = fixture.viewModel
        let empty = ConnectionGroup(name: "Sandbox")
        try viewModel.groupStorage.addGroup(empty)
        viewModel.loadConnections()
        let outlineView = WelcomeNSOutlineView()
        let window = makeWindow(hosting: outlineView)
        defer { window.orderOut(nil) }
        let coordinator = attach(outlineView: outlineView, to: viewModel)

        viewModel.searchText = "sandbox"
        viewModel.submitSearch()

        #expect(coordinator.selectedRows() == [.group(empty.id)])
    }

    private func makeWindow(hosting outlineView: WelcomeNSOutlineView) -> NSWindow {
        let scrollView = SidebarOutlineScaffold.makeScrollView(
            outlineView: outlineView,
            configuration: SidebarOutlineScaffold.Configuration(
                columnIdentifier: "WelcomeConnectionColumn",
                allowsMultipleSelection: true,
                rowSizePreference: .matchSystem,
                style: .inset
            )
        )
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 480),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = scrollView
        return window
    }

    private func attach(outlineView: WelcomeNSOutlineView, to viewModel: WelcomeViewModel) -> WelcomeOutlineCoordinator {
        let coordinator = WelcomeOutlineCoordinator(viewModel: viewModel)
        outlineView.dataSource = coordinator
        outlineView.delegate = coordinator
        coordinator.attach(outlineView: outlineView)
        return coordinator
    }
}

@MainActor
struct WelcomeTagSuggestionsTests {
    private let fixture: WelcomeLibraryFixture

    init() throws {
        fixture = try WelcomeLibraryFixture()
    }

    @available(macOS 15.0, *)
    @Test("Typing offers the used tags whose name contains the text, and nothing for no text")
    func suggestsMatchingUsedTags() throws {
        let suggestions = WelcomeTagSuggestions(viewModel: fixture.viewModel)

        let response = suggestions.suggestions(for: "PRO")

        #expect(response.itemSections.map(\.title) == ["Tags"])
        #expect(response.itemSections.flatMap(\.items).map(\.title) == ["prod"])
        #expect(suggestions.suggestions(for: "  ").itemSections.isEmpty)
    }

    @available(macOS 15.0, *)
    @Test("A tag already filtering is not offered again")
    func skipsActiveTags() throws {
        fixture.viewModel.setTagFilter(fixture.prod.id, isOn: true)

        let titles = WelcomeTagSuggestions(viewModel: fixture.viewModel).suggestions(for: "e")
            .itemSections.flatMap(\.items).map(\.title)

        #expect(titles == ["eu-west"])
    }

    @available(macOS 15.0, *)
    @Test("Choosing a suggestion filters by the tag and clears the typed text")
    func choosingASuggestionFilters() throws {
        let suggestions = WelcomeTagSuggestions(viewModel: fixture.viewModel)
        fixture.viewModel.searchText = "pro"
        let item = try #require(suggestions.suggestions(for: "pro").itemSections.first?.items.first)

        suggestions.textField(NSSearchField(), didSelect: item)

        #expect(fixture.viewModel.tagFilterIds == [fixture.prod.id])
        #expect(fixture.viewModel.searchText.isEmpty)
        #expect(suggestions.textField(NSSearchField(), textCompletionFor: item) == nil)
    }
}
