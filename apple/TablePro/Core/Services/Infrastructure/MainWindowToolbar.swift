//
//  MainWindowToolbar.swift
//  TablePro
//

import AppKit
import Combine
import os

@MainActor
internal final class MainWindowToolbar: NSObject, NSToolbarDelegate {
    private var itemStateObservation: AnyCancellable?
    private var tabStateObservation: AnyCancellable?
    private var rewindAvailabilityObservation: AnyCancellable?
    private var executionObservation: AnyCancellable?
    nonisolated internal static let lifecycleLogger = Logger(subsystem: "com.TablePro", category: "NativeTabLifecycle")

    // Never bump for a changed default set: measured on macOS 27, AppKit splices new defaults into a saved arrangement,
    // after the default each one follows, and prunes identifiers the delegate stops vending, so a bump only throws away
    // the user's layout and display mode (`scripts/probes/check-toolbar-autosave-reorder.sh`). Not measured on macOS 13
    // or 14.
    internal static let toolbarIdentifier = NSToolbar.Identifier("com.TablePro.main.toolbar.v4")

    // Weak: the workspace owns the coordinator, and a strong reference kept a torn-down connection alive in every
    // registry walk. Repointed on a switch, because reassigning `NSWindow.toolbar` rebuilds the titlebar.
    internal private(set) weak var coordinator: MainContentCoordinator?

    // Switch Connection is the window's command, so it cannot go through the connection that just went away.
    internal weak var windowController: MainSplitViewController?

    internal let managedToolbar: NSToolbar
    private var itemStateObservationGeneration = 0
    private var cancellables: Set<AnyCancellable> = []

    // `NSToolbarItem` keeps no shortcut of its own, so the factory records which one each item advertises.
    private var shortcutBindings: [NSToolbarItem.Identifier: ToolbarShortcutBinding] = [:]

    // AppKit validates an overflowed item as a menu item, so its entry is mapped back to the item it stands for.
    private var menuFormIdentifiers: [Selector: NSToolbarItem.Identifier] = [:]

    // What the app hid, written only by `apply(_:)`. After a Customize Toolbar visit AppKit's own visibility readings
    // over-report for good (`ToolbarVisibility`).
    internal private(set) var visibility = ToolbarVisibility()

    // Typing rebuilds the key and compares it; nothing is written unless it moved.
    private var appliedVisibilityKey: ToolbarContext.VisibilityKey?

    // The schema a table load fetches after its rows lands with no event, so Add Row stayed dim until the pointer moved.
    private var validatedSchemaStamp: ToolbarSchemaStamp?

    private var validationPassContext: ToolbarContext?

    private var isVisibilityReapplyScheduled = false

    // Whether the Routine Debugger module is on; its controls are vended only then, so turning it off prunes them.
    internal var debugItemsEnabled: @MainActor () -> Bool = {
        AppModuleSettings.shared.isEnabled(.routineDebugger)
    }

    internal var debugItemsRecord = ToolbarDebugItemsRecord()

    // Carried from the publisher, which fires before `FeatureAccess.state` holds the new value.
    internal private(set) var showsSupportItem = FeatureAccess.shared.showsSupportPrompt

    // `NSMenu.delegate` is weak, so the toolbar keeps the delegates of the menus it builds.
    internal let safeModeMenuDelegate = SafeModeMenuDelegate()
    internal let importFormatMenuDelegate = ImportFormatMenuDelegate()
    internal let databaseMenuDelegate = ActivityDatabaseMenuDelegate()
    internal let schemaMenuDelegate = ActivitySchemaMenuDelegate()

    override internal convenience init() {
        self.init(managedToolbar: ContextValidatedToolbar(identifier: Self.toolbarIdentifier))
    }

    internal init(managedToolbar: NSToolbar, autosaves: Bool = SplitViewAutosaveName.allowsAutosave) {
        self.managedToolbar = managedToolbar
        super.init()
        self.managedToolbar.delegate = self
        // Finder's default, and one titlebar row. An autosaved display mode is restored after this, so a user's choice wins.
        self.managedToolbar.displayMode = .iconOnly
        self.managedToolbar.allowsUserCustomization = true
        self.managedToolbar.autosavesConfiguration = autosaves
        self.managedToolbar.centeredItemIdentifiers = [Self.activity]
        // The hop matters: without it the items are mutated part way through the settings write that triggered them.
        AppEvents.shared.keyboardSettingsChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] in self?.refreshShortcutHints() }
            .store(in: &cancellables)
        FeatureAccess.shared.$state
            .map(FeatureAccess.resolveShowsSupportPrompt(state:))
            .removeDuplicates()
            .dropFirst()
            .sink { [weak self] shows in
                guard let self else { return }
                self.showsSupportItem = shows
                self.apply(self.visibility)
            }
            .store(in: &cancellables)
    }

    // AppKit writes a tooltip and an overflow key equivalent once, when the item is vended, and never revisits either.
    private func refreshShortcutHints() {
        for item in allItems() {
            applyShortcutBinding(to: item)
        }
        for item in managedToolbar.items {
            (item as? ToolbarViewSwitcherItem)?.refreshShortcutHints()
        }
    }

    internal func bindShortcut(_ shortcut: ShortcutAction?, description: String, to item: NSToolbarItem) {
        guard let shortcut else {
            item.toolTip = description
            return
        }
        shortcutBindings[item.itemIdentifier] = ToolbarShortcutBinding(
            shortcut: shortcut,
            description: description
        )
        applyShortcutBinding(to: item)
    }

    internal func bindMenuForm(action: Selector, to itemIdentifier: NSToolbarItem.Identifier) {
        menuFormIdentifiers[action] = itemIdentifier
    }

    // Nil for a menu item this toolbar did not build.
    internal func itemIdentifier(forMenuFormAction action: Selector?) -> NSToolbarItem.Identifier? {
        action.flatMap { menuFormIdentifiers[$0] }
    }

    // Writing `toolTip` directly dropped the shortcut hint on every connection switch.
    internal func updateShortcutDescription(_ description: String, for id: NSToolbarItem.Identifier) {
        shortcutBindings[id]?.description = description
    }

    internal func applyShortcutBinding(to item: NSToolbarItem) {
        guard let binding = shortcutBindings[item.itemIdentifier] else { return }
        let keyboard = AppSettingsManager.shared.keyboard
        item.toolTip = keyboard.shortcutHint(binding.description, for: binding.shortcut)
        (item as? StatefulToolbarItem)?.applyToolTip()
        guard let menuItem = item.menuFormRepresentation, menuItem.submenu == nil else { return }
        MenuItemFactory.apply(shortcut: binding.shortcut, keyboard: keyboard, to: menuItem)
    }

    internal func shortcutHint(for id: NSToolbarItem.Identifier) -> String {
        guard let binding = shortcutBindings[id] else { return "" }
        return AppSettingsManager.shared.keyboard.shortcutHint(binding.description, for: binding.shortcut)
    }

    // `windowDidBecomeKey` runs on every activation, so an unchanged connection returns here.
    internal func repoint(to coordinator: MainContentCoordinator?) {
        guard self.coordinator !== coordinator else { return }
        // The switcher belongs to the connection that is going away.
        windowController?.switcherPresenter.dismiss()
        itemStateObservationGeneration += 1
        self.coordinator = coordinator
        observeItemState()
        refreshConnectionScopedItems()
        refreshContext(forcing: true)
        managedToolbar.validateVisibleItems()
    }

    func invalidate() {
        // The panel surface is a free-standing `NSPanel`, so nothing else takes it down with the window.
        windowController?.switcherPresenter.dismiss()
        itemStateObservationGeneration += 1
        itemStateObservation = nil
        tabStateObservation = nil
        rewindAvailabilityObservation = nil
        executionObservation = nil
        coordinator = nil
    }

    // `validateVisibleItems()` is what re-reads every stateful item, so each observer only asks for a pass. The tab
    // manager publishes on every tab edit but plain typing, so its observer only compares the visibility key.
    private func observeItemState() {
        itemStateObservation = nil
        tabStateObservation = nil
        rewindAvailabilityObservation = nil
        executionObservation = nil
        guard let coordinator else { return }
        let generation = itemStateObservationGeneration
        let coordinatorIdentifier = ObjectIdentifier(coordinator)
        itemStateObservation = coordinator.toolbarState.onMainActorChange { [weak self] in
            guard let self, self.isObserving(generation, coordinatorIdentifier) else { return }
            self.refreshContext()
            self.revalidate()
        }
        tabStateObservation = coordinator.tabManager.onMainActorChange { [weak self] in
            guard let self, self.isObserving(generation, coordinatorIdentifier) else { return }
            self.refreshContext()
            self.revalidateWhenTheSchemaMoves()
        }
        rewindAvailabilityObservation = coordinator.services.queryHistoryManager.rewindAvailability
            .onMainActorChange { [weak self] in
                guard let self, self.isObserving(generation, coordinatorIdentifier) else { return }
                self.revalidate()
            }
        // A query ends without any event, so no window update would re-read Run, Stop or the activity status.
        executionObservation = coordinator.$tabExecution
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                guard let self, self.isObserving(generation, coordinatorIdentifier) else { return }
                self.revalidate()
            }
    }

    private func revalidate() {
        TabInvalidationSignposts.shared.record(.toolbarValidate)
        managedToolbar.validateVisibleItems()
    }

    private func revalidateWhenTheSchemaMoves() {
        let stamp = coordinator?.tabManager.selectedTab.map(ToolbarSchemaStamp.init(tab:))
        guard stamp != validatedSchemaStamp else { return }
        validatedSchemaStamp = stamp
        revalidate()
    }

    // A callback queued before a repoint must not act on the connection that replaced its own.
    private func isObserving(_ generation: Int, _ coordinatorIdentifier: ObjectIdentifier) -> Bool {
        generation == itemStateObservationGeneration
            && coordinatorIdentifier == coordinator.map { ObjectIdentifier($0) }
    }

    // A label is not part of what `validate()` reconsiders, so text that follows the connection is pushed here.
    private func refreshConnectionScopedItems() {
        for item in allItems() {
            switch item.itemIdentifier {
            case Self.previewSQL:
                updateShortcutDescription(previewDescription, for: Self.previewSQL)
                applyShortcutBinding(to: item)
            default:
                continue
            }
        }
    }

    // Follows the tab kind the key carries, never the staged change: a Create Table draft raises and drops that as it
    // turns valid and invalid, which flipped the label and reflowed the titlebar while the user typed.
    private func refreshCommitVerb(for tabKind: TabType?) {
        let verb = ToolbarContextResolver.commitVerb(for: tabKind)
        for item in managedToolbar.items where item.itemIdentifier == Self.saveChanges && item.label != verb {
            apply(label: verb, to: item)
            updateShortcutDescription(verb, for: Self.saveChanges)
            applyShortcutBinding(to: item)
            (item as? StatefulToolbarItem)?.refreshTitle()
        }
    }

    // The overflow entry keeps the title it was built with.
    private func apply(label: String, to item: NSToolbarItem) {
        item.label = label
        item.paletteLabel = label
        item.menuFormRepresentation?.title = label
    }

    private func allItems() -> [NSToolbarItem] {
        managedToolbar.items.flatMap { item -> [NSToolbarItem] in
            guard let group = item as? NSToolbarItemGroup else { return [item] }
            return [item] + group.subitems
        }
    }

    // MARK: - Validation

    // AppKit also validates an item as it joins the toolbar, outside any pass, and that question takes a fresh read.
    internal func validationContext() -> ToolbarContext {
        validationPassContext ?? currentContext()
    }

    // The context walks the coordinator, so a pass builds it once for every item it asks about.
    internal func withinValidationPass(_ validate: () -> Void) {
        guard validationPassContext == nil else {
            validate()
            return
        }
        validationPassContext = currentContext()
        defer { validationPassContext = nil }
        validate()
    }

    // MARK: - Visibility

    // `forcing` re-establishes the shape on a repoint and when the toolbar reaches its window: `isHidden` is never
    // persisted, so every launch starts from an all-visible toolbar.
    internal func refreshContext(forcing: Bool = false) {
        let key = currentVisibilityKey()
        guard forcing || key != appliedVisibilityKey else { return }
        appliedVisibilityKey = key
        refreshCommitVerb(for: key.tabKind)
        apply(ToolbarContextResolver.visibility(for: key))
    }

    // `isHidden` only: `insertItem` and `removeItem` write the shared arrangement to disk and reach every other window.
    // The pass is required, because the setter runs no validation and a shown item keeps its old `isEnabled`. Below
    // macOS 15 there is no `isHidden`, so the full set stands and the contextual items dim.
    internal func apply(_ visibility: ToolbarVisibility) {
        guard #available(macOS 15.0, *) else { return }
        self.visibility = visibility
        let hideable = ToolbarContextResolver.hideableItems(showsDebugItems: debugItemsEnabled())
        for item in managedToolbar.items where hideable.contains(item.itemIdentifier) {
            item.isHidden = item.itemIdentifier == Self.supportTablePro
                ? !showsSupportItem
                : visibility.hides(item.itemIdentifier)
        }
        revalidate()
    }

    // Next turn, because an announced item is not in `NSToolbar.items` until the notification returns.
    internal func scheduleVisibilityReapply() {
        guard !isVisibilityReapplyScheduled else { return }
        isVisibilityReapplyScheduled = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.isVisibilityReapplyScheduled = false
            self.apply(self.visibility)
        }
    }

    // MARK: - Identifiers

    // `nonisolated`: `ToolbarContextResolver` reads these off the main actor.
    nonisolated static let activity = NSToolbarItem.Identifier("com.TablePro.toolbar.activity")
    nonisolated static let viewSwitcher = NSToolbarItem.Identifier("com.TablePro.toolbar.viewSwitcher")
    nonisolated static let run = NSToolbarItem.Identifier("com.TablePro.toolbar.run")
    nonisolated static let stop = NSToolbarItem.Identifier("com.TablePro.toolbar.stop")
    nonisolated static let refresh = NSToolbarItem.Identifier("com.TablePro.toolbar.refresh")
    nonisolated static let saveChanges = NSToolbarItem.Identifier("com.TablePro.toolbar.saveChanges")
    nonisolated static let addRow = NSToolbarItem.Identifier("com.TablePro.toolbar.addRow")
    nonisolated static let quickSwitcher = NSToolbarItem.Identifier("com.TablePro.toolbar.quickSwitcher")
    nonisolated static let newTab = NSToolbarItem.Identifier("com.TablePro.toolbar.newTab")
    nonisolated static let previewSQL = NSToolbarItem.Identifier("com.TablePro.toolbar.previewSQL")
    nonisolated static let results = NSToolbarItem.Identifier("com.TablePro.toolbar.results")
    nonisolated static let filter = NSToolbarItem.Identifier("com.TablePro.toolbar.filter")
    // `.toggleInspector` is macOS 14, so 13 gets an app-owned identifier.
    nonisolated static let inspector: NSToolbarItem.Identifier = {
        if #available(macOS 14.0, *) {
            return .toggleInspector
        }
        return NSToolbarItem.Identifier("com.TablePro.toolbar.inspector")
    }()
    nonisolated static let exportTables = NSToolbarItem.Identifier("com.TablePro.toolbar.export")
    nonisolated static let importTables = NSToolbarItem.Identifier("com.TablePro.toolbar.import")
    nonisolated static let restorePreviousValues = NSToolbarItem
        .Identifier("com.TablePro.toolbar.restorePreviousValues")
    nonisolated static let backForwardGroup = NSToolbarItem.Identifier("com.TablePro.toolbar.backForwardGroup")
    nonisolated static let supportTablePro = NSToolbarItem.Identifier("com.TablePro.toolbar.supportTablePro")
    nonisolated static let navigateBack = NSToolbarItem.Identifier("com.TablePro.toolbar.navigateBack")
    nonisolated static let navigateForward = NSToolbarItem.Identifier("com.TablePro.toolbar.navigateForward")
    nonisolated static let debugContinue = NSToolbarItem.Identifier("com.TablePro.toolbar.debug.continue")
    nonisolated static let debugStepOver = NSToolbarItem.Identifier("com.TablePro.toolbar.debug.stepOver")
    nonisolated static let debugStepInto = NSToolbarItem.Identifier("com.TablePro.toolbar.debug.stepInto")
    nonisolated static let debugStepOut = NSToolbarItem.Identifier("com.TablePro.toolbar.debug.stepOut")
    nonisolated static let debugStop = NSToolbarItem.Identifier("com.TablePro.toolbar.debug.stop")
    nonisolated static let debugItemIdentifiers: [NSToolbarItem.Identifier] = [
        debugContinue, debugStepOver, debugStepInto, debugStepOut, debugStop,
    ]
    // Xcode's pair. The steps live in the debug tab's own bar and the palette.
    nonisolated static let debugDefaultItemIdentifiers: [NSToolbarItem.Identifier] = [debugContinue, debugStop]

    // The run that the trailing commands sit in, in order; the debug pair goes ahead of whichever is still there.
    nonisolated static let trailingCommandIdentifiers: [NSToolbarItem.Identifier] = [viewSwitcher, saveChanges, stop, run]

    // MARK: - NSToolbarDelegate

    // The sidebar toggle stands ahead of `.sidebarTrackingSeparator` so it follows the divider. The trailing run ends in
    // the prominent action (HIG: one primary action, on the trailing side). The `.flexibleSpace` after
    // `.inspectorTrackingSeparator` pins the inspector toggle to the window edge: items after a tracking separator lay
    // out from the divider, so without it the toggle walked inward as the pane opened (WWDC23 10054).
    nonisolated internal static var defaultItemIdentifiers: [NSToolbarItem.Identifier] {
        var items: [NSToolbarItem.Identifier] = [
            .toggleSidebar,
            .sidebarTrackingSeparator,
            backForwardGroup,
            .flexibleSpace,
            activity,
            .flexibleSpace,
        ]
        // First of the trailing commands, in a glass circle of its own: the space keeps it out of New Tab's group.
        // Shown only to someone who has not paid, through `isHidden`; older systems have no way to hide it from a
        // supporter, so their prospects find it on the Welcome window and in the TablePro menu.
        if #available(macOS 15.0, *) {
            items.append(contentsOf: [supportTablePro, .space])
        }
        items.append(contentsOf: [
            // On screen at every tab count: the tab bar, and its +, shows only from the second tab.
            newTab,
            // On by default: filtering is how rows are narrowed, and the status bar no longer carries the toggle.
            filter,
            addRow,
        ])
        items.append(contentsOf: trailingCommandIdentifiers)
        if #available(macOS 14.0, *) {
            items.append(.inspectorTrackingSeparator)
        }
        items.append(contentsOf: [.flexibleSpace, inspector])
        return items
    }

    // Every identifier here must be one the delegate can build: answered nil, AppKit prunes it from the saved arrangement.
    nonisolated internal static let allowedItemIdentifiers: [NSToolbarItem.Identifier] = defaultItemIdentifiers + [
        refresh,
        previewSQL,
        results,
        exportTables,
        importTables,
        restorePreviousValues,
        quickSwitcher,
    ]

    nonisolated internal static func defaultItems(includingDebugItems: Bool) -> [NSToolbarItem.Identifier] {
        let items = defaultItemIdentifiers
        guard includingDebugItems, let index = items.firstIndex(of: viewSwitcher) else { return items }
        return Array(items[..<index]) + debugDefaultItemIdentifiers + Array(items[index...])
    }

    internal func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        Self.defaultItems(includingDebugItems: debugItemsEnabled())
    }

    internal func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        debugItemsEnabled() ? Self.allowedItemIdentifiers + Self.debugItemIdentifiers : Self.allowedItemIdentifiers
    }

    // Replaced under test, where no window hosts the toolbar.
    internal var isInWindow: @MainActor () -> Bool = { false }

    // Pushed by the one writer of a module's state, so no toolbar listens for module changes while the module is off.
    internal static func applyModuleChange() {
        for window in NSApp.windows {
            guard let owner = window.toolbar?.delegate as? MainWindowToolbar else { continue }
            owner.reconcileDebugItems()
            owner.refreshContext(forcing: true)
        }
    }

    // Run when the module changes and when the toolbar reaches a window, after it restored its saved arrangement: a
    // change made while no connection window was open would otherwise never reach the arrangement. Inserted or removed
    // in place, because reassigning the toolbar rebuilds the whole titlebar.
    internal func reconcileDebugItems() {
        guard windowController?.view.window != nil || isInWindow() else { return }
        let wanted = debugItemsEnabled()
        guard debugItemsRecord.isApplied != wanted else { return }
        debugItemsRecord.record(wanted)
        let debugIdentifiers = Set(Self.debugItemIdentifiers)
        if wanted {
            let present = managedToolbar.items.contains { debugIdentifiers.contains($0.itemIdentifier) }
            let anchors = Set(Self.trailingCommandIdentifiers)
            if !present, let index = managedToolbar.items.firstIndex(where: { anchors.contains($0.itemIdentifier) }) {
                for (offset, identifier) in Self.debugDefaultItemIdentifiers.enumerated() {
                    managedToolbar.insertItem(withItemIdentifier: identifier, at: index + offset)
                }
            }
        } else {
            for index in managedToolbar.items.indices.reversed()
            where debugIdentifiers.contains(managedToolbar.items[index].itemIdentifier) {
                managedToolbar.removeItem(at: index)
            }
        }
    }
}

// The module state last written into the shared arrangement. Toolbars sharing an identifier copy each other's edits, so
// a change is written once, by the first toolbar in a window to see it, and a person who then removes the pair keeps it
// removed. Kept beside the arrangement, in the domain AppKit autosaves it to, so it outlives the launch: a module turned on
// before any connection window opened still reaches a customized arrangement. Missing reads as off, which is what an
// arrangement saved before the module existed holds.
internal struct ToolbarDebugItemsRecord {
    static let key = "com.TablePro.main.toolbar.v4.debugItems"

    let defaults: UserDefaults

    init(defaults: UserDefaults = AppStorageEnvironment.shared.defaults) {
        self.defaults = defaults
    }

    var isApplied: Bool {
        defaults.bool(forKey: Self.key)
    }

    func record(_ applied: Bool) {
        defaults.set(applied, forKey: Self.key)
    }
}

// The selected tab and the versions a load bumps as its rows and then its schema land.
internal struct ToolbarSchemaStamp: Equatable {
    let tabId: UUID
    let schemaVersion: Int
    let metadataVersion: Int

    init(tab: QueryTab) {
        tabId = tab.id
        schemaVersion = tab.schemaVersion
        metadataVersion = tab.metadataVersion
    }
}
