import AppKit
import Combine
import SwiftUI
import TableProPluginKit

// The navigator bar on top and the filter bar at the bottom are window chrome: they stand through a connection switch
// and follow the connection on screen. Only the list between them belongs to a connection, so that is what the window
// swaps.
@MainActor
internal final class SidebarContainerViewController: NSViewController {
    private let navigatorBar = SidebarNavigatorBar()
    private let searchField = SidebarFilterField()
    private lazy var addButton = SidebarPullDownButton(
        symbolName: "plus",
        label: String(localized: "Add"),
        identifier: "sidebar-add"
    ) { [weak self] menu in
        self?.fillAddMenu(menu)
    }
    private lazy var recentButton: NSButton = {
        let title = String(localized: "Show Only Recent Tables")
        let button = NSButton(
            image: NSImage(systemSymbolName: "clock", accessibilityDescription: title) ?? NSImage(),
            target: self,
            action: #selector(toggleRecentFilter(_:))
        )
        button.setButtonType(.pushOnPushOff)
        button.isBordered = false
        button.toolTip = title
        button.setAccessibilityIdentifier("sidebar-recent-filter")
        return button
    }()
    private lazy var actionsButton = SidebarPullDownButton(
        symbolName: "ellipsis.circle",
        label: String(localized: "Actions"),
        identifier: "sidebar-actions"
    ) { [weak self] menu in
        self?.fillActionsMenu(menu)
    }
    private lazy var filterRow = NSStackView(views: [addButton, searchField, recentButton, actionsButton])
    // Stacked under the list: as this split item's accessory AppKit backs it with the hard edge, a band over the glass.
    private let filterBar = NSView()
    private let listHost = WorkspacePaneHost()
    private var sidebarState: SharedSidebarState?
    // The navigator the field's focus was last written for; a rebind to another connection does not move it.
    private var focusScope: SidebarNavigator?
    private var observationTask: Task<Void, Never>?
    private var pendingFilterSubmit: AnyCancellable?
    private var filterPopover: NSPopover?
    private var listAboveFilterBar: NSLayoutConstraint?
    private var listAtBottom: NSLayoutConstraint?

    // A navigator the user picked, reported to the window, which owns the sidebar and whether it is open.
    internal var onNavigatorSelection: ((SidebarNavigator) -> Void)?
    // The window fills the Add menu, since its items reach the window's controller or the Queries navigator.
    internal var fillCreationMenu: ((NSMenu, SidebarNavigator) -> Void)?

    internal init() {
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("SidebarContainerViewController does not support NSCoder init")
    }

    internal func show(_ controller: NSViewController?) {
        listHost.show(controller)
    }

    internal var shownPane: NSViewController? {
        listHost.shown
    }

    internal var selectedNavigator: SidebarNavigator? {
        navigatorBar.selectedNavigator
    }

    internal var isNavigatorBarEnabled: Bool {
        navigatorBar.isEnabled
    }

    internal var isFilterBarHidden: Bool {
        filterBar.isHidden
    }

    // History and Search draw their own fields on top, so the bar shows for Objects and Queries only.
    private func applyFilterBarVisibility() {
        let navigator = sidebarState?.selectedNavigator ?? .objects
        let hidden = navigator == .history || navigator == .search
        guard isViewLoaded else { return }
        filterBar.isHidden = hidden
        listAboveFilterBar?.isActive = !hidden
        listAtBottom?.isActive = hidden
    }

    internal var isFilterEnabled: Bool {
        searchField.isEnabled
    }

    internal var filterText: String {
        searchField.stringValue
    }

    override func loadView() {
        view = NSView()

        navigatorBar.translatesAutoresizingMaskIntoConstraints = false
        navigatorBar.isEnabled = false
        navigatorBar.target = self
        navigatorBar.action = #selector(navigatorChanged(_:))
        view.addSubview(navigatorBar)

        // Standing and dimmed until a connection is up: the HIG dims a control that does not apply yet.
        searchField.isEnabled = false
        searchField.placeholderString = String(localized: "Filter Tables")
        searchField.sendsSearchStringImmediately = true
        searchField.delegate = self
        searchField.onFocus = { [weak self] in self?.writeFilterFocus(true) }
        searchField.setAccessibilityIdentifier("sidebar-filter")
        searchField.setAccessibilityLabel(String(localized: "Filter Tables"))
        searchField.setContentHuggingPriority(.defaultLow, for: .horizontal)

        addButton.isEnabled = false
        recentButton.isHidden = true
        actionsButton.isHidden = true
        for button in [addButton, recentButton, actionsButton] as [NSView] {
            button.setContentHuggingPriority(.required, for: .horizontal)
        }

        // `detachesHiddenViews` takes a hidden button's width with it, so the field grows into the gap.
        filterRow.translatesAutoresizingMaskIntoConstraints = false
        filterRow.orientation = .horizontal
        filterRow.alignment = .centerY
        filterRow.spacing = 6
        filterRow.detachesHiddenViews = true
        filterBar.addSubview(filterRow)
        let rowInsets = [
            filterRow.leadingAnchor.constraint(equalTo: filterBar.leadingAnchor, constant: 10),
            filterRow.trailingAnchor.constraint(equalTo: filterBar.trailingAnchor, constant: -10),
        ]
        // A margin, not an invariant: it yields when the window narrows the sidebar to the rail.
        for inset in rowInsets { inset.priority = .defaultHigh }
        // Borderless, it would otherwise shrink to the symbol.
        NSLayoutConstraint.activate(rowInsets + [
            recentButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 20),
            recentButton.heightAnchor.constraint(greaterThanOrEqualToConstant: 20),
            filterRow.topAnchor.constraint(equalTo: filterBar.topAnchor, constant: 6),
            filterRow.bottomAnchor.constraint(equalTo: filterBar.bottomAnchor, constant: -6),
        ])

        addChild(listHost)
        let hostingView = listHost.view
        hostingView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(hostingView)

        let navigatorInsets = [
            navigatorBar.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 10),
            navigatorBar.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -10),
        ]
        for inset in navigatorInsets { inset.priority = .defaultHigh }
        NSLayoutConstraint.activate(navigatorInsets + [
            navigatorBar.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 5),
            hostingView.topAnchor.constraint(equalTo: navigatorBar.bottomAnchor, constant: 6),
            hostingView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            hostingView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])

        filterBar.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(filterBar)
        let listAboveFilterBar = hostingView.bottomAnchor.constraint(equalTo: filterBar.topAnchor)
        self.listAboveFilterBar = listAboveFilterBar
        listAtBottom = hostingView.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        NSLayoutConstraint.activate([
            filterBar.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            filterBar.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            filterBar.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            listAboveFilterBar,
        ])
        applyFilterBarVisibility()
    }

    // Asked of the field's ancestors too: focusing a field nobody can see puts the keyboard nowhere.
    func focusSearchField() {
        guard !searchField.isHiddenOrHasHiddenAncestor else { return }
        view.window?.makeFirstResponder(searchField)
    }

    // Both lists subclass `SidebarOutlineView`, and only the mounted one is in the subtree.
    @discardableResult
    func focusObjectList() -> Bool {
        guard let outlineView = mountedObjectList, let window = view.window else { return false }
        return window.makeFirstResponder(outlineView)
    }

    var hasObjectList: Bool {
        mountedObjectList != nil
    }

    private var mountedObjectList: SidebarOutlineView? {
        listHost.view.firstDescendant(of: SidebarOutlineView.self)
    }

    // Nil on the Queries navigator, whose list is not the object tree.
    private var mountedObjectTree: DatabaseTreeOutlineCoordinator? {
        (mountedObjectList as? DatabaseTreeNSOutlineView)?.primaryActionTarget
    }

    // Only while it holds the keyboard: Command-Delete there drops objects, never the open tab's rows.
    var focusedObjectTree: DatabaseTreeOutlineCoordinator? {
        guard let list = mountedObjectList, view.window?.firstResponder === list else { return nil }
        return mountedObjectTree
    }

    var canCreateBrowsedTableFolder: Bool {
        mountedObjectTree?.canCreateBrowsedFolder ?? false
    }

    func createBrowsedTableFolder() {
        guard let tree = mountedObjectTree, tree.canCreateBrowsedFolder else { return }
        tree.createFolder(in: .browsed)
    }

    // Anchored on the filter field, the piece of chrome that outlives a workspace switch and that they scope.
    func presentFilter(_ target: SidebarFilterTarget, connectionId: UUID, sidebarState: SharedSidebarState) {
        guard !searchField.isHiddenOrHasHiddenAncestor else { return }
        filterPopover?.close()
        filterPopover = PopoverPresenter.show(
            relativeTo: searchField.bounds,
            of: searchField,
            preferredEdge: .maxY,
            behavior: .transient
        ) { _ in
            DatabaseTreeFilterPopover(
                connectionId: connectionId,
                target: target,
                selection: sidebarState.filterSelection(for: target),
                onChange: { sidebarState.setFilterSelection($0, for: target) }
            )
        }
    }

    func updateSidebarState(_ state: SharedSidebarState?) {
        observationTask?.cancel()
        // The popover lists the databases of the connection the field is leaving.
        filterPopover?.close()
        filterPopover = nil
        // The connection the field leaves would never hear its editing end.
        if state !== sidebarState {
            pendingFilterSubmit = nil
            writeFilterFocus(false)
        }
        self.sidebarState = state
        guard let state else {
            searchField.isEnabled = false
            searchField.stringValue = ""
            searchField.placeholderString = String(localized: "Filter Tables")
            searchField.setAccessibilityLabel(String(localized: "Filter Tables"))
            addButton.isEnabled = false
            recentButton.isHidden = true
            actionsButton.isHidden = true
            navigatorBar.isEnabled = false
            navigatorBar.selectedNavigator = nil
            applyFilterBarVisibility()
            return
        }
        searchField.isEnabled = true
        addButton.isEnabled = true
        navigatorBar.isEnabled = true
        focusScope = state.selectedNavigator
        // Applied now rather than by the observation task a turn later, so no control shows the last connection's list.
        syncFromState(state)
        observationTask = Task { @MainActor [weak self] in
            guard let self else { return }
            while !Task.isCancelled {
                self.syncFromState(state)
                await Self.awaitChange(state: state)
            }
        }
    }

    private static func awaitChange(state: SharedSidebarState) async {
        let box = ObservationContinuationBox()
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                box.attach(continuation)
                box.hold(state.onMainActorChange {
                    box.resume()
                })
            }
        } onCancel: {
            box.resume()
        }
    }

    deinit {
        observationTask?.cancel()
    }

    // View > Objects and the other navigator commands write the same state the bar does, so the bar follows them.
    private func syncFromState(_ state: SharedSidebarState) {
        navigatorBar.selectedNavigator = state.selectedNavigator
        let isObjects = state.selectedNavigator == .objects
        let activeText: String
        let placeholder: String
        switch state.selectedNavigator {
        case .objects, .history, .search:
            activeText = state.searchText
            placeholder = String(localized: "Filter Tables")
        case .queries:
            activeText = state.queriesSearchText
            placeholder = String(localized: "Filter Queries")
        }
        recentButton.isHidden = !isObjects
        recentButton.state = state.showsOnlyRecentTables ? .on : .off
        actionsButton.isHidden = false
        applyFilterBarVisibility()

        if searchField.stringValue != activeText {
            searchField.stringValue = activeText
        }
        searchField.placeholderString = placeholder
        searchField.setAccessibilityLabel(placeholder)

        // The field keeps editing through a navigator switch, so the focus follows the list it now filters.
        if state.selectedNavigator != focusScope {
            pendingFilterSubmit = nil
            focusScope = state.selectedNavigator
            writeFilterFocus(isObjects && searchField.currentEditor() != nil)
        }
    }

    // `NSSegmentedControl` sends its action for the selected segment too, measured on macOS 27, and the command
    // collapses the sidebar on a second press of the navigator it shows.
    @objc private func navigatorChanged(_ sender: SidebarNavigatorBar) {
        guard let navigator = sender.selectedNavigator, navigator != sidebarState?.selectedNavigator else { return }
        onNavigatorSelection?(navigator)
    }

    @objc private func toggleRecentFilter(_ sender: NSButton) {
        sidebarState?.showsOnlyRecentTables = sender.state == .on
    }

    private func fillAddMenu(_ menu: NSMenu) {
        guard let navigator = sidebarState?.selectedNavigator else { return }
        fillCreationMenu?(menu, navigator)
    }

    private var databaseType: DatabaseType? {
        sidebarState.flatMap { DatabaseManager.shared.session(for: $0.connectionId)?.connection.type }
    }

    // The row menu's commands for a row that is only selected, so nothing in the list needs a right-click.
    private func fillActionsMenu(_ menu: NSMenu) {
        guard sidebarState?.selectedNavigator == .queries else {
            mountedObjectTree?.fillActionsMenu(menu)
            appendViewOptions(to: menu)
            return
        }
        guard let queries = (mountedObjectList as? FavoritesNSOutlineView)?.favoritesCoordinator else {
            // No list stands while there is nothing saved, so what is left to do is make something.
            fillAddMenu(menu)
            return
        }
        queries.fillActionsMenu(menu)
    }

    private func appendViewOptions(to menu: NSMenu) {
        let containers = sidebarState.flatMap { state in
            databaseType.flatMap { SidebarViewOptionsMenu.ContainerOption.resolve(databaseType: $0, sidebarState: state) }
        }
        let options = NSMenu()
        SidebarMenuBuilder.fill(
            options,
            with: SidebarViewOptionsMenu.currentSections(containers: containers),
            target: self,
            action: #selector(performViewOption(_:))
        )
        if !menu.items.isEmpty {
            menu.addItem(.separator())
            menu.addItem(.sectionHeaderCompat(title: SidebarViewOptionsMenu.title))
        }
        for item in options.items {
            options.removeItem(item)
            menu.addItem(item)
        }
    }

    @objc private func performViewOption(_ sender: NSMenuItem) {
        guard let box = sender.representedObject as? SidebarMenuCommandBox<SidebarMenuCommand> else { return }
        _ = SidebarViewOptionsMenu.apply(box.command, sidebarState: sidebarState, databaseType: databaseType)
    }
}

extension SidebarContainerViewController: NSSearchFieldDelegate {
    func controlTextDidChange(_ obj: Notification) {
        guard let field = obj.object as? NSSearchField else { return }
        writeSearchText(field.stringValue)
    }

    func searchFieldDidEndSearching(_ sender: NSSearchField) {
        writeSearchText("")
    }

    func controlTextDidEndEditing(_ obj: Notification) {
        pendingFilterSubmit = nil
        writeFilterFocus(false)
    }

    // Names the list rather than the next key view: with Keyboard Navigation on, the next key view is a bar button.
    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        switch commandSelector {
        case #selector(NSResponder.moveDown(_:)):
            return submitFilter() || focusObjectList()
        case #selector(NSResponder.insertNewline(_:)):
            _ = submitFilter()
            return true
        default:
            return false
        }
    }

    @discardableResult
    private func submitFilter() -> Bool {
        pendingFilterSubmit = nil
        if let tree = mountedObjectTree {
            return tree.focusFromSearch()
        }
        if let queries = (mountedObjectList as? FavoritesNSOutlineView)?.favoritesCoordinator {
            let hasQuery = !(sidebarState?.queriesSearchText.trimmingCharacters(in: .whitespaces).isEmpty ?? true)
            return queries.focusFromSearch(hasQuery: hasQuery)
        }
        // No Results replaces the outline. The connection's model can still apply the last edit now.
        guard let state = sidebarState, state.selectedNavigator == .objects,
              let model = SidebarViewModel.existing(for: state.connectionId) else { return false }
        pendingFilterSubmit = model.objectListMounted
            .prefix(untilOutputFrom: state.$searchText.dropFirst())
            .sink { [weak self, weak state] in
                guard let self, let tree = self.mountedObjectTree else { return }
                self.pendingFilterSubmit = nil
                guard let state, state.selectedNavigator == .objects,
                      tree.sidebarState === state, self.searchField.currentEditor() != nil else { return }
                tree.focusFromSearch()
            }
        model.flushFilterQuery()
        return true
    }

    private func writeSearchText(_ text: String) {
        guard let sidebarState else { return }
        switch sidebarState.selectedNavigator {
        case .objects, .history, .search:
            // The outline settles on the trimmed text the filter applies, so the trace waits for that.
            let applied = text.trimmingCharacters(in: .whitespaces)
            InteractionTracer.shared.begin(.sidebarFilter, key: sidebarState.connectionId.uuidString, subject: applied)
            sidebarState.searchText = text
        case .queries:
            sidebarState.queriesSearchText = text
        }
    }

    // Only Objects reads the all-schema listing a search starts, so only it marks focus.
    private func writeFilterFocus(_ isFocused: Bool) {
        guard let sidebarState, sidebarState.isFilterFieldFocused != isFocused else { return }
        guard !isFocused || sidebarState.selectedNavigator == .objects else { return }
        sidebarState.isFilterFieldFocused = isFocused
    }
}

// The delegate hears of editing only from the first keystroke, and a search starts at focus.
private final class SidebarFilterField: NSSearchField {
    var onFocus: (() -> Void)?

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()
        guard became else { return false }
        onFocus?()
        // AppKit sets up selection navigation on the first caret move, about 15 ms once per launch; asking here keeps
        // that cost out of the first keystroke of a search over a large catalog.
        _ = (currentEditor() as? NSTextView)?.textLayoutManager?.textSelectionNavigation
        return true
    }
}

private final class ObservationContinuationBox: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var resumed = false
    private var observation: AnyCancellable?

    // Keeps the subscription alive until the continuation resumes.
    func hold(_ cancellable: AnyCancellable) {
        lock.lock()
        defer { lock.unlock() }
        guard !resumed else { return }
        observation = cancellable
    }

    func attach(_ continuation: CheckedContinuation<Void, Never>) {
        lock.lock()
        defer { lock.unlock() }
        guard !resumed else {
            continuation.resume()
            return
        }
        self.continuation = continuation
    }

    func resume() {
        lock.lock()
        defer { lock.unlock() }
        guard !resumed else { return }
        observation = nil
        resumed = true
        continuation?.resume()
        continuation = nil
    }
}
