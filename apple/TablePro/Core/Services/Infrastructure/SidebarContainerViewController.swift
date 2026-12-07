//
//  SidebarContainerViewController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

@MainActor
internal final class SidebarContainerViewController: NSViewController {
    private let scopeControl = SidebarScopeControl()
    private let searchField = SidebarFilterField()
    private let viewOptionsButton = SidebarViewOptionsButton()
    private lazy var filterRow = NSStackView(views: [searchField, viewOptionsButton])
    private let listHost = WorkspacePaneHost()
    private var sidebarState: SharedSidebarState?
    private var focusScope: SidebarTab?
    private var observationTask: Task<Void, Never>?
    private var filterPopover: NSPopover?

    internal var onScopeSelection: ((SidebarTab) -> Void)?

    internal func show(_ controller: NSViewController?) {
        listHost.show(controller)
    }

    internal var shownPane: NSViewController? {
        listHost.shown
    }

    internal var selectedScope: SidebarTab? {
        scopeControl.selectedTab
    }

    internal var isScopeEnabled: Bool {
        scopeControl.isEnabled
    }

    internal var isFilterEnabled: Bool {
        searchField.isEnabled
    }

    internal var filterText: String {
        searchField.stringValue
    }

    init() {
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("SidebarContainerViewController does not support NSCoder init")
    }

    override func loadView() {
        view = NSView()

        scopeControl.translatesAutoresizingMaskIntoConstraints = false
        scopeControl.isEnabled = false
        scopeControl.target = self
        scopeControl.action = #selector(scopeChanged(_:))
        view.addSubview(scopeControl)

        searchField.translatesAutoresizingMaskIntoConstraints = false
        searchField.isEnabled = false
        searchField.placeholderString = String(localized: "Filter")
        searchField.controlSize = .regular
        searchField.sendsSearchStringImmediately = true
        searchField.delegate = self
        searchField.onFocus = { [weak self] in self?.writeFilterFocus(true) }
        searchField.setAccessibilityIdentifier("sidebar-filter")
        searchField.setAccessibilityLabel(String(localized: "Filter"))

        viewOptionsButton.isHidden = true
        viewOptionsButton.setContentHuggingPriority(.required, for: .horizontal)

        filterRow.translatesAutoresizingMaskIntoConstraints = false
        filterRow.orientation = .horizontal
        filterRow.alignment = .centerY
        filterRow.spacing = 6
        filterRow.detachesHiddenViews = true
        view.addSubview(filterRow)

        addChild(listHost)
        let hostingView = listHost.view
        hostingView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(hostingView)

        let insets = [
            scopeControl.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 10),
            scopeControl.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -10),
            filterRow.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 10),
            filterRow.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -10),
        ]
        for inset in insets {
            inset.priority = .defaultHigh
        }
        NSLayoutConstraint.activate(insets + [
            scopeControl.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 5),
            filterRow.topAnchor.constraint(equalTo: scopeControl.bottomAnchor, constant: 6),

            hostingView.topAnchor.constraint(equalTo: filterRow.bottomAnchor, constant: 5),
            hostingView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            hostingView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            hostingView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    func focusSearchField() {
        guard !searchField.isHiddenOrHasHiddenAncestor else { return }
        view.window?.makeFirstResponder(searchField)
    }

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

    // Nil on the Favorites tab, whose list is not the object tree.
    private var mountedObjectTree: DatabaseTreeOutlineCoordinator? {
        (mountedObjectList as? DatabaseTreeNSOutlineView)?.primaryActionTarget
    }

    var canCreateBrowsedTableFolder: Bool {
        mountedObjectTree?.canCreateBrowsedFolder ?? false
    }

    func createBrowsedTableFolder() {
        guard let tree = mountedObjectTree, tree.canCreateBrowsedFolder else { return }
        tree.createFolder(in: .browsed)
    }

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
        filterPopover?.close()
        filterPopover = nil
        // The connection the field leaves would never hear its editing end.
        if state !== sidebarState { writeFilterFocus(false) }
        self.sidebarState = state
        guard let state else {
            searchField.isEnabled = false
            searchField.stringValue = ""
            searchField.placeholderString = String(localized: "Filter")
            searchField.setAccessibilityLabel(String(localized: "Filter"))
            viewOptionsButton.isHidden = true
            scopeControl.isEnabled = false
            scopeControl.selectedTab = nil
            return
        }
        searchField.isEnabled = true
        scopeControl.isEnabled = true
        viewOptionsButton.isHidden = state.selectedSidebarTab != .tables
        scopeControl.selectedTab = state.selectedSidebarTab
        focusScope = state.selectedSidebarTab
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

    private func syncFromState(_ state: SharedSidebarState) {
        scopeControl.selectedTab = state.selectedSidebarTab
        let activeText: String
        let placeholder: String
        switch state.selectedSidebarTab {
        case .tables:
            activeText = state.searchText
            placeholder = String(localized: "Filter")
            viewOptionsButton.isHidden = false
        case .favorites:
            activeText = state.favoritesSearchText
            placeholder = String(localized: "Filter favorites")
            viewOptionsButton.isHidden = true
        }

        if searchField.stringValue != activeText {
            searchField.stringValue = activeText
        }
        searchField.placeholderString = placeholder
        searchField.setAccessibilityLabel(placeholder)

        // The field keeps editing through a flip of the list, so the focus follows the list it now filters.
        if state.selectedSidebarTab != focusScope {
            focusScope = state.selectedSidebarTab
            writeFilterFocus(state.selectedSidebarTab == .tables && searchField.currentEditor() != nil)
        }
    }

    @objc private func scopeChanged(_ sender: SidebarScopeControl) {
        guard let tab = sender.selectedTab, tab != sidebarState?.selectedSidebarTab else { return }
        onScopeSelection?(tab)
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
        writeFilterFocus(false)
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        guard commandSelector == #selector(NSResponder.moveDown(_:)) else { return false }
        return focusObjectList()
    }

    private func writeSearchText(_ text: String) {
        guard let sidebarState else { return }
        switch sidebarState.selectedSidebarTab {
        case .tables:
            // The outline settles on the trimmed text the filter applies, so the trace waits for that.
            let applied = text.trimmingCharacters(in: .whitespaces)
            InteractionTracer.shared.begin(.sidebarFilter, key: sidebarState.connectionId.uuidString, subject: applied)
            sidebarState.searchText = text
        case .favorites:
            sidebarState.favoritesSearchText = text
        }
    }

    // Favorites filters its own list and never reads the all-schema listing, so only Tables marks focus.
    private func writeFilterFocus(_ isFocused: Bool) {
        guard let sidebarState, sidebarState.isFilterFieldFocused != isFocused else { return }
        guard !isFocused || sidebarState.selectedSidebarTab == .tables else { return }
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
        // AppKit sets up a field editor's selection navigation on its first caret move, about 15 ms once per launch;
        // asking for it here keeps that cost out of the first keystroke of a search over a large catalog.
        _ = (currentEditor() as? NSTextView)?.textLayoutManager?.textSelectionNavigation
        return true
    }
}

private final class ObservationContinuationBox: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var resumed = false
    private var observation: AnyCancellable?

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
