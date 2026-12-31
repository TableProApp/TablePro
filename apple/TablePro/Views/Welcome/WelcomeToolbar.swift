//
//  WelcomeToolbar.swift
//  TablePro
//

import AppKit
import Combine
import TableProConnectionLibrary

extension NSToolbarItem.Identifier {
    static let welcomeProject = NSToolbarItem.Identifier("welcome-toolbar-project")
    static let welcomeTags = NSToolbarItem.Identifier("welcome-toolbar-tags")
    static let welcomeSort = NSToolbarItem.Identifier("welcome-toolbar-sort")
    static let welcomeActions = NSToolbarItem.Identifier("welcome-toolbar-actions")
    static let welcomeSearch = NSToolbarItem.Identifier("welcome-toolbar-search")
}

// AppKit on purpose: SwiftUI's bridged toolbar and `.searchable` cost the Welcome window's first
// frame about 100 ms of main-thread time, more than anything else in it.
@MainActor
internal final class WelcomeToolbarController: NSObject, NSToolbarDelegate, NSSearchFieldDelegate, NSMenuDelegate {
    internal static let toolbarIdentifier = NSToolbar.Identifier("com.TablePro.welcome.toolbar")

    private let viewModel: WelcomeViewModel
    private weak var tagsItem: NSMenuToolbarItem?
    private let tagsMenu = NSMenu(title: String(localized: "Tags"))
    private let sortMenu = NSMenu(title: String(localized: "Sort By"))
    private let actionsMenu = NSMenu(title: String(localized: "Actions"))
    private(set) weak var searchItem: NSSearchToolbarItem?
    private(set) weak var projectButton: NSPopUpButton?
    private(set) lazy var projectSwitcher = ProjectPopUpController(actions: ProjectPopUpActions(
        select: { [weak self] in self?.viewModel.selectProject($0) },
        selectVault: { [weak self] in self?.viewModel.selectVault($0) },
        newProject: { [weak self] in self?.viewModel.requestNewProject() },
        manageProjects: { [weak self] in self?.viewModel.requestManageProjects() }
    ))
    private(set) var tagsSymbol = WelcomeToolbarController.tagsSymbol(isActive: false)
    // `suggestionsDelegate` is weak.
    private var tagSuggestions: AnyObject?
    private var cancellables: Set<AnyCancellable> = []

    internal init(viewModel: WelcomeViewModel) {
        self.viewModel = viewModel
        super.init()
        tagsMenu.delegate = self
        sortMenu.delegate = self
        actionsMenu.delegate = self
    }

    internal func install(in window: NSWindow) {
        let toolbar = NSToolbar(identifier: Self.toolbarIdentifier)
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        if #available(macOS 15.0, *) {
            toolbar.allowsDisplayModeCustomization = false
        }
        window.toolbar = toolbar
        window.toolbarStyle = .unified
        observeViewModel()
    }

    internal func beginSearch() {
        searchItem?.beginSearchInteraction()
    }

    private func observeViewModel() {
        viewModel.$searchText
            .sink { [weak self] text in
                guard let field = self?.searchItem?.searchField, field.stringValue != text else { return }
                field.stringValue = text
            }
            .store(in: &cancellables)

        viewModel.$projects
            .combineLatest(viewModel.$activeProjectId, viewModel.$vaults, viewModel.$activeVaultID)
            .sink { [weak self] projects, activeProjectId, vaults, activeVaultID in
                self?.showProjects(projects, activeProjectId: activeProjectId, vaults: vaults, activeVaultID: activeVaultID)
            }
            .store(in: &cancellables)

        viewModel.$tagFilter
            .map(\.isActive)
            .removeDuplicates()
            .sink { [weak self] isActive in
                self?.showTagsSymbol(Self.tagsSymbol(isActive: isActive))
            }
            .store(in: &cancellables)
    }

    // MARK: - NSToolbarDelegate

    internal func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [
            .sidebarTrackingSeparator, .welcomeProject, .flexibleSpace, .welcomeTags, .welcomeSort, .welcomeActions,
            .welcomeSearch
        ]
    }

    internal func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }

    internal func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        switch itemIdentifier {
        case .welcomeProject:
            return makeProjectItem(itemIdentifier)
        case .welcomeTags:
            let item = makeMenuItem(
                itemIdentifier,
                label: String(localized: "Tags"),
                toolTip: String(localized: "Show connections with the selected tags"),
                symbol: tagsSymbol,
                menu: tagsMenu
            )
            item.image = Self.tagsImage(symbol: tagsSymbol)
            tagsItem = item
            return item
        case .welcomeSort:
            return makeMenuItem(
                itemIdentifier,
                label: String(localized: "Sort By"),
                toolTip: String(localized: "Sort connections"),
                symbol: "arrow.up.arrow.down",
                menu: sortMenu
            )
        case .welcomeActions:
            return makeMenuItem(
                itemIdentifier,
                label: String(localized: "Actions"),
                toolTip: String(localized: "Actions"),
                symbol: "ellipsis.circle",
                menu: actionsMenu
            )
        case .welcomeSearch:
            return makeSearchItem(itemIdentifier)
        default:
            return nil
        }
    }

    internal static func tagsSymbol(isActive: Bool) -> String {
        isActive ? "tag.fill" : "tag"
    }

    // The filled symbol is the only other sign that a tag filter hides connections.
    private static func tagsImage(symbol: String) -> NSImage? {
        let description = symbol == tagsSymbol(isActive: true)
            ? String(localized: "Tags, Filtered")
            : String(localized: "Tags")
        return NSImage(systemSymbolName: symbol, accessibilityDescription: description)
    }

    private func makeMenuItem(
        _ identifier: NSToolbarItem.Identifier,
        label: String,
        toolTip: String,
        symbol: String,
        menu: NSMenu
    ) -> NSMenuToolbarItem {
        let item = NSMenuToolbarItem(itemIdentifier: identifier)
        item.label = label
        item.paletteLabel = label
        item.toolTip = toolTip
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
        item.showsIndicator = true
        item.menu = menu
        return item
    }

    private func makeProjectItem(_ identifier: NSToolbarItem.Identifier) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: identifier)
        let label = String(localized: "Project")
        item.label = label
        item.paletteLabel = label
        item.toolTip = String(localized: "Switch Project")
        let button = ProjectPopUpController.makeButton()
        item.view = button
        projectButton = button
        showProjects(
            viewModel.projects,
            activeProjectId: viewModel.activeProjectId,
            vaults: viewModel.vaults,
            activeVaultID: viewModel.activeVaultID
        )
        return item
    }

    private func showProjects(
        _ projects: [ConnectionProject],
        activeProjectId: UUID?,
        vaults: [TeamLibraryVault],
        activeVaultID: String?
    ) {
        guard let projectButton else { return }
        projectSwitcher.apply(
            ProjectMenuModel.entries(
                projects: projects,
                activeProjectId: activeProjectId,
                vaults: vaults,
                activeVaultID: activeVaultID
            ),
            to: projectButton
        )
    }

    private func makeSearchItem(_ identifier: NSToolbarItem.Identifier) -> NSToolbarItem {
        let item = NSSearchToolbarItem(itemIdentifier: identifier)
        item.label = String(localized: "Search")
        item.paletteLabel = String(localized: "Search")
        let field = item.searchField
        field.placeholderString = String(localized: "Search Connections")
        // The view model debounces, as it did for `.searchable`, so every keystroke goes through.
        field.sendsSearchStringImmediately = true
        field.sendsWholeSearchString = false
        field.stringValue = viewModel.searchText
        field.delegate = self
        field.target = self
        field.action = #selector(searchFieldChanged(_:))
        field.setAccessibilityIdentifier("welcome-toolbar-search")
        if #available(macOS 15.0, *) {
            let suggestions = WelcomeTagSuggestions(viewModel: viewModel)
            field.suggestionsDelegate = suggestions
            tagSuggestions = suggestions
        }
        searchItem = item
        return item
    }

    private func showTagsSymbol(_ symbol: String) {
        guard symbol != tagsSymbol else { return }
        tagsSymbol = symbol
        tagsItem?.image = Self.tagsImage(symbol: symbol)
    }

    // MARK: - Actions

    @objc private func searchFieldChanged(_ sender: NSSearchField) {
        viewModel.searchText = sender.stringValue
    }

    @objc private func sortBy(_ sender: NSMenuItem) {
        guard let mode = sender.representedObject as? LibrarySortMode else { return }
        viewModel.setSortMode(mode)
    }

    @objc private func toggleTagFilter(_ sender: NSMenuItem) {
        guard let tagId = sender.representedObject as? UUID else { return }
        viewModel.setTagFilter(tagId, isOn: sender.state != .on)
    }

    @objc private func matchTags(_ sender: NSMenuItem) {
        guard let match = sender.representedObject as? LibraryTagMatch else { return }
        viewModel.tagMatch = match
    }

    @objc private func performAction(_ sender: NSMenuItem) {
        guard let box = sender.representedObject as? SidebarMenuCommandBox<WelcomeMenuCommand> else { return }
        viewModel.perform(box.command)
    }

    @objc private func clearTagFilters(_ sender: Any?) {
        viewModel.clearTagFilters()
    }

    // MARK: - NSSearchFieldDelegate

    internal func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        guard commandSelector == #selector(NSResponder.insertNewline(_:)) else { return false }
        viewModel.submitSearch()
        return true
    }

    // MARK: - NSMenuDelegate

    internal func menuNeedsUpdate(_ menu: NSMenu) {
        guard menu !== actionsMenu else { return fillActionsMenu(menu) }
        menu.removeAllItems()
        // The toolbar shows these menus as pull-downs, which take item 0 as their title and never list it.
        menu.addItem(NSMenuItem())
        if menu === sortMenu {
            fillSortMenu(menu)
        } else {
            fillTagsMenu(menu)
        }
    }

    // The list's row menu for the rows that are selected, so none of its commands needs a right-click.
    private func fillActionsMenu(_ menu: NSMenu) {
        SidebarMenuBuilder.fill(
            menu,
            with: WelcomeMenuSpec.actionSections(
                for: viewModel.menuContext(for: viewModel.selection),
                showsRecent: viewModel.outline.sections.contains { $0.kind == .recent }
            ),
            target: self,
            action: #selector(performAction(_:)),
            showsShortcuts: false
        )
        menu.insertItem(NSMenuItem(), at: 0)
    }

    private func fillSortMenu(_ menu: NSMenu) {
        for option in WelcomeSortOption.allCases {
            menu.addItem(menuEntry(
                option.title,
                action: #selector(sortBy(_:)),
                value: option.mode,
                isOn: option.mode == viewModel.sortMode
            ))
        }
    }

    private func fillTagsMenu(_ menu: NSMenu) {
        let tags = viewModel.availableTags
        guard !tags.isEmpty else {
            let none = NSMenuItem(title: String(localized: "No Tags"), action: nil, keyEquivalent: "")
            none.isEnabled = false
            menu.addItem(none)
            return
        }
        let activeIds = Set(viewModel.tagFilterIds)
        for tag in tags {
            let entry = menuEntry(
                tag.name,
                action: #selector(toggleTagFilter(_:)),
                value: tag.id,
                isOn: activeIds.contains(tag.id)
            )
            entry.image = ConnectionLibrarySymbols.tagImage(for: tag.color)
            menu.addItem(entry)
        }

        let filter = viewModel.tagFilter
        if filter.offersMatch {
            menu.addItem(.separator())
            menu.addItem(.sectionHeaderCompat(title: String(localized: "Match")))
            for match in LibraryTagMatch.allCases {
                menu.addItem(menuEntry(
                    Self.title(for: match),
                    action: #selector(matchTags(_:)),
                    value: match,
                    isOn: match == filter.match
                ))
            }
        }
        if filter.isActive {
            menu.addItem(.separator())
            menu.addItem(menuEntry(String(localized: "Clear Filters"), action: #selector(clearTagFilters(_:)), value: nil, isOn: false))
        }
    }

    internal static func title(for match: LibraryTagMatch) -> String {
        switch match {
        case .any: return String(localized: "Any Selected Tag")
        case .all: return String(localized: "All Selected Tags")
        }
    }

    private func menuEntry(_ title: String, action: Selector, value: Any?, isOn: Bool) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: action, keyEquivalent: "")
        entry.target = self
        entry.representedObject = value
        entry.state = isOn ? .on : .off
        return entry
    }
}

// Picking a tag while typing reaches a tag filter without opening the Tags menu.
@available(macOS 15.0, *)
@MainActor
internal final class WelcomeTagSuggestions: NSTextSuggestionsDelegate {
    internal typealias SuggestionItemType = UUID

    private weak var viewModel: WelcomeViewModel?

    internal init(viewModel: WelcomeViewModel) {
        self.viewModel = viewModel
    }

    internal func suggestions(for text: String) -> ItemResponse {
        let tags = viewModel?.tagSuggestions(matching: text) ?? []
        guard !tags.isEmpty else { return ItemResponse() }
        let items = tags.map { tag -> Item in
            var item = Item(representedValue: tag.id, title: tag.name)
            item.image = ConnectionLibrarySymbols.tagImage(for: tag.color)
            return item
        }
        return ItemResponse(itemSections: [ItemSection(title: String(localized: "Tags"), items: items)])
    }

    internal func textField(_ textField: NSTextField, provideUpdatedSuggestions responseHandler: @escaping (ItemResponse) -> Void) {
        responseHandler(suggestions(for: textField.stringValue))
    }

    // A tag name typed into the field would filter by text as well as by the tag.
    internal func textField(_ textField: NSTextField, textCompletionFor item: Item) -> String? {
        nil
    }

    internal func textField(_ textField: NSTextField, didSelect item: Item) {
        viewModel?.applyTagSuggestion(item.representedValue)
    }
}
