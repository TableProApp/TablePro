//
//  CompareSyncWindowController.swift
//  TablePro
//
//  The Compare & Sync window.
//
//  Shaped like FileMerge's result window rather than an assistant: one
//  persistent window with a customizable, autosaving toolbar, which is what
//  Apple ships for a comparison the user re-runs. The four-step wizard this
//  replaces had no toolbar, so it grew a numbered step header and a bottom
//  action bar, both of which the HIG names directly: "Avoid creating custom
//  window UI" and "Avoid putting critical information or actions in a bottom
//  bar, because people often relocate a window in a way that hides its bottom
//  edge."
//
//  The toolbar is attached in `init`, after the session exists, because a
//  delegate that returns nil for an item while `autosavesConfiguration` is on
//  permanently prunes that item from the saved configuration on disk.
//

import AppKit
import SwiftUI

internal extension NSToolbarItem.Identifier {
    static let compareSource = NSToolbarItem.Identifier("com.TablePro.compare.source")
    static let compareSwap = NSToolbarItem.Identifier("com.TablePro.compare.swap")
    static let compareTarget = NSToolbarItem.Identifier("com.TablePro.compare.target")
    static let compareMode = NSToolbarItem.Identifier("com.TablePro.compare.mode")
    static let compareRun = NSToolbarItem.Identifier("com.TablePro.compare.run")
    static let compareSearch = NSToolbarItem.Identifier("com.TablePro.compare.search")
}

@MainActor
internal final class CompareSyncWindowController: NSWindowController,
    NSWindowDelegate, NSToolbarDelegate, NSUserInterfaceValidations {
    private static var controllers: [UUID?: CompareSyncWindowController] = [:]

    private let session = CompareSyncSession()
    internal let windowId = UUID()
    private var isCloseApproved = false
    private lazy var runner = CompareRunner(session: session)
    private lazy var endpointMenus = CompareEndpointToolbarController(
        session: session,
        windowProvider: { [weak self] in self?.window }
    ) { [weak self] in
        self?.endpointsChanged()
    }
    private weak var modeControl: NSSegmentedControl?
    private weak var searchToolbarItem: NSSearchToolbarItem?
    private var shownPrimaryAction: CompareSyncPrimaryAction?
    private var renderedEndpoints: String?
    private let windowBackdrop: ThemeWindowBackdrop

    internal static func window(for windowId: UUID) -> NSWindow? {
        controllers.values.first { $0.windowId == windowId }?.window
    }

    internal static func present(prefillSource connectionId: UUID?) {
        let controller = controllers[connectionId] ?? CompareSyncWindowController(prefillSource: connectionId)
        controllers[connectionId] = controller
        controller.showWindow(nil)
        controller.window?.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate()
    }

    private init(prefillSource connectionId: UUID?) {
        let window = Self.makeWindow()
        windowBackdrop = ThemeWindowBackdrop(window: window)
        super.init(window: window)

        CompareSyncRunRegistry.shared.track(session, windowId: windowId) { [weak self] in
            self?.closeWithoutAsking()
        }
        applyPrefill(connectionId)
        Self.install(makeContentController(), in: window)
        window.delegate = self
        window.applyAutosaveName(WindowIdentifier.compareSync)
        installToolbar(on: window)
        /// A restored data comparison has a pair but no table list, and the list is what the mode
        /// needs before anything can be ticked. Routed through the one chrome refresh so the
        /// subtitle, the picker titles and the load all follow the same rule.
        refreshEndpointChrome()
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    private static let contentSize = NSSize(width: 1_100, height: 700)

    internal static func makeWindow() -> NSWindow {
        let window = SecondaryWindowShell.makeWindow(
            identifier: WindowIdentifier.compareSync,
            size: contentSize,
            minSize: NSSize(width: 720, height: 460)
        )
        window.title = String(localized: "Compare & Sync")
        window.isRestorable = false
        return window
    }

    // Taking a content controller shrinks a window to that controller's view.
    internal static func install(_ content: NSViewController, in window: NSWindow) {
        window.contentViewController = content
        window.setContentSize(contentSize)
    }

    private func makeContentController() -> NSViewController {
        CompareSplitViewController(
            session: session,
            actions: CompareResultsActions(
                compare: { [weak self] in self?.runner.compare() },
                generateScript: { [weak self] in self?.runner.buildScript() },
                showOptions: { [weak self] in self?.presentOptionsSheet() },
                chooseEndpoint: { [weak self] side in self?.endpointMenus.choose(side) }
            )
        )
    }

    /// The window opens where it was left, which is what makes running the same comparison again
    /// one press of Compare rather than a walk back through both pickers, the mode and the options.
    /// A connection the window was opened *from* still wins the source, because that is what the
    /// user just pointed at.
    private func applyPrefill(_ connectionId: UUID?) {
        let prefilled = connectionId.flatMap { id -> DatabaseEndpoint? in
            let connections = ConnectionStorage.shared.loadConnections()
            guard let match = connections.first(where: { $0.id == id }) else { return nil }
            return DatabaseEndpoint.from(connection: match)
        }
        guard let setup = CompareSyncProfileStorage.shared.lastSetup() else {
            session.source = prefilled
            return
        }
        session.restore(setup, keepingSource: prefilled)
    }

    // MARK: - Toolbar

    private func installToolbar(on window: NSWindow) {
        window.toolbar = Self.makeToolbar(delegate: self)
    }

    internal static func makeToolbar(delegate: NSToolbarDelegate?) -> NSToolbar {
        let toolbar = NSToolbar(identifier: "com.TablePro.CompareSyncToolbar")
        toolbar.delegate = delegate
        // The source and target items still read as words in this mode; an autosaved Icon and Text is restored over it.
        toolbar.displayMode = .iconOnly
        toolbar.allowsUserCustomization = true
        toolbar.autosavesConfiguration = SplitViewAutosaveName.allowsAutosave
        return toolbar
    }

    // Three groups (HIG Toolbars: "aim for a maximum of three"): the pair being compared, the mode, then the filter and the
    // one prominent action, which is Compare until there are differences and Apply… after. Generate Script, Group By,
    // Options and Saved Comparisons are commands of Database > Compare; an item this delegate no longer returns leaves a
    // saved configuration too.
    internal func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [
            .compareSource, .compareSwap, .compareTarget,
            .flexibleSpace,
            .compareMode,
            .flexibleSpace,
            .compareSearch, .compareRun
        ]
    }

    internal func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar) + [.space]
    }

    internal func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        switch itemIdentifier {
        case .compareSource:
            return endpointMenus.item(for: .source, identifier: itemIdentifier)
        case .compareTarget:
            return endpointMenus.item(for: .target, identifier: itemIdentifier)
        case .compareSwap:
            return button(
                itemIdentifier,
                label: String(localized: "Swap"),
                symbol: "arrow.left.arrow.right",
                action: #selector(swapEndpoints(_:))
            )
        case .compareMode:
            return modeItem(itemIdentifier)
        case .compareRun:
            let primary = currentPrimaryAction
            return button(
                itemIdentifier,
                label: primary.title,
                symbol: primary.symbol,
                action: #selector(performPrimaryAction(_:)),
                prominent: true,
                visibility: .high
            )
        case .compareSearch:
            return searchItem(itemIdentifier)
        default:
            return nil
        }
    }

    /// `toolTip` is deliberately not the item's own label. The HIG says to "consider offering
    /// context-sensitive tooltips" with "different text for a control's different states" and, in
    /// the same breath, to "avoid repeating a control's name in its tooltip". Repeating the name is
    /// what this did, so a disabled Apply explained nothing. `validateUserInterfaceItem` refreshes
    /// the tip from the session's reason every time AppKit validates.
    private func button(
        _ identifier: NSToolbarItem.Identifier,
        label: String,
        symbol: String,
        action: Selector,
        prominent: Bool = false,
        visibility: NSToolbarItem.VisibilityPriority = .standard
    ) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = label
        item.paletteLabel = label
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
        item.action = action
        item.target = self
        item.isBordered = true
        item.visibilityPriority = visibility
        item.menuFormRepresentation = NSMenuItem(title: label, action: action, keyEquivalent: "")
        item.menuFormRepresentation?.target = self
        if prominent {
            item.applyProminentStyle()
        }
        return item
    }

    private func modeItem(_ identifier: NSToolbarItem.Identifier) -> NSToolbarItem {
        let control = NSSegmentedControl(
            labels: CompareSyncMode.allCases.map { $0.displayName },
            trackingMode: .selectOne,
            target: self,
            action: #selector(modeChanged(_:))
        )
        control.selectedSegment = CompareSyncMode.allCases.firstIndex(of: session.mode) ?? 0
        modeControl = control
        let item = NSToolbarItem(itemIdentifier: identifier)
        /// Not "Compare": the button beside it already carries that label, and two toolbar items
        /// reading the same word cannot be told apart in the overflow menu or by VoiceOver.
        item.label = String(localized: "Mode")
        item.paletteLabel = String(localized: "What to Compare")
        item.toolTip = String(localized: "Compare structure or data")
        item.view = control
        /// A view-backed item collapses to an inert titled entry in the overflow menu unless it
        /// supplies its own. Without this, narrowing the window took Structure and Data away with
        /// no way to switch back.
        let overflow = NSMenuItem(title: String(localized: "Compare"), action: nil, keyEquivalent: "")
        let submenu = NSMenu()
        for mode in CompareSyncMode.allCases {
            let entry = NSMenuItem(title: mode.displayName, action: #selector(modePicked(_:)), keyEquivalent: "")
            entry.target = self
            entry.representedObject = mode.rawValue
            entry.state = session.mode == mode ? .on : .off
            submenu.addItem(entry)
        }
        overflow.submenu = submenu
        item.menuFormRepresentation = overflow
        return item
    }

    /// The segmented control is seeded once at construction, so anything that writes `session.mode`
    /// from elsewhere, loading a saved comparison for instance, used to leave the toolbar showing
    /// the other mode while the panes had already switched.
    private func syncModeControl() {
        guard let index = CompareSyncMode.allCases.firstIndex(of: session.mode) else { return }
        if modeControl?.selectedSegment != index {
            modeControl?.selectedSegment = index
        }
        modeControl?.isEnabled = !session.isBusy
    }

    // Database > Compare > Saved Comparisons, built when it opens, so a comparison saved a moment ago is in the list.
    internal func fillSavedComparisons(_ menu: NSMenu) {
        menu.removeAllItems()
        let profiles = session.savedProfiles
        for profile in profiles {
            let entry = NSMenuItem(title: profile.name, action: #selector(loadProfile(_:)), keyEquivalent: "")
            entry.target = self
            entry.representedObject = profile.id
            entry.toolTip = describe(profile)
            menu.addItem(entry)
        }
        guard !profiles.isEmpty else {
            let none = NSMenuItem(title: String(localized: "No Saved Comparisons"), action: nil, keyEquivalent: "")
            none.isEnabled = false
            menu.addItem(none)
            return
        }
        menu.addItem(.separator())
        let delete = NSMenuItem(title: String(localized: "Delete"), action: nil, keyEquivalent: "")
        let deleteMenu = NSMenu(title: delete.title)
        for profile in profiles {
            let entry = NSMenuItem(title: profile.name, action: #selector(deleteProfile(_:)), keyEquivalent: "")
            entry.target = self
            entry.representedObject = profile.id
            deleteMenu.addItem(entry)
        }
        delete.submenu = deleteMenu
        menu.addItem(delete)
    }

    private func describe(_ profile: CompareSyncProfile) -> String {
        String(
            format: String(localized: "%1$@ → %2$@, %3$@"),
            profile.source.database, profile.target.database, profile.mode.displayName
        )
    }

    @objc private func loadProfile(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? UUID,
              let profile = session.savedProfiles.first(where: { $0.id == id }) else { return }
        guard session.apply(profile) else { return }
        refreshEndpointChrome()
    }

    @objc private func deleteProfile(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? UUID,
              let profile = session.savedProfiles.first(where: { $0.id == id }) else { return }
        session.deleteProfile(profile, undoManager: window?.undoManager)
    }

    // A name is input, so it is asked in a small sheet rather than an alert with a bare field (HIG Alerts).
    @objc internal func saveComparison(_ sender: Any?) {
        guard session.source != nil, session.target != nil else { return }
        presentDialog(CompareSaveComparisonSheet(
            onSave: { [weak self] name in
                self?.dismissSheet()
                self?.session.saveProfile(named: name)
            },
            onCancel: { [weak self] in self?.dismissSheet() }
        ))
    }

    /// `NSSearchToolbarItem` stretches past `preferredWidthForSearchField` to absorb whatever slack
    /// the toolbar has: measured at 325pt in a 1400pt window against a preferred 240, which is why
    /// the field swallowed a third of the toolbar. The preferred width is documented as the width
    /// it takes "whenever it gets the keyboard focus", not a cap, so the cap has to be a real
    /// constraint on the field. `NSSearchToolbarItem.h`: "If specifying custom width constraints to
    /// the search field, they should not conflict with this value", so both are the same number.
    ///
    /// The field is configured before it is assigned, which is the order the header asks for:
    /// "While inside the toolbar item, the field properties and layout constraints are managed by
    /// the item. The field should be configured before assigned."
    private func searchItem(_ identifier: NSToolbarItem.Identifier) -> NSSearchToolbarItem {
        let field = NSSearchField()
        field.sendsWholeSearchString = false
        field.sendsSearchStringImmediately = true
        field.placeholderString = String(localized: "Filter by name")
        field.target = self
        field.action = #selector(searchChanged(_:))
        field.stringValue = session.searchText

        let item = NSSearchToolbarItem(itemIdentifier: identifier)
        item.label = String(localized: "Filter")
        item.paletteLabel = String(localized: "Filter")
        item.toolTip = String(localized: "Show only the objects whose name contains this text")
        item.searchField = field
        item.preferredWidthForSearchField = Self.searchFieldWidth
        field.widthAnchor.constraint(lessThanOrEqualToConstant: Self.searchFieldWidth).isActive = true
        item.visibilityPriority = .low
        searchToolbarItem = item
        return item
    }

    private static let searchFieldWidth: CGFloat = 220

    // MARK: - Actions

    @objc internal func runComparison(_ sender: Any?) {
        runner.compare()
    }

    @objc internal func generateScript(_ sender: Any?) {
        runner.buildScript()
    }

    @objc internal func applyToTarget(_ sender: Any?) {
        presentApplySheet()
    }

    @objc internal func performPrimaryAction(_ sender: Any?) {
        switch currentPrimaryAction {
        case .compare: runner.compare()
        case .apply: presentApplySheet()
        }
    }

    private var currentPrimaryAction: CompareSyncPrimaryAction {
        CompareSyncPrimaryAction.resolve(lastAction: session.lastAction, canApply: session.canApply)
    }

    // The toolbar's one prominent item follows the session: Compare, then Apply… once there is something to write.
    private func syncPrimaryItem() {
        let primary = currentPrimaryAction
        guard shownPrimaryAction != primary,
              let item = window?.toolbar?.items.first(where: { $0.itemIdentifier == .compareRun }) else { return }
        shownPrimaryAction = primary
        item.label = primary.title
        item.paletteLabel = primary.title
        item.image = NSImage(systemSymbolName: primary.symbol, accessibilityDescription: primary.title)
        item.menuFormRepresentation?.title = primary.title
    }

    /// `swapEndpoints` resets on its own, so only the chrome half runs here. Calling the whole
    /// funnel reset the session twice for one press, which advanced the setup generation twice and
    /// wrote the remembered setup twice.
    @objc internal func swapEndpoints(_ sender: Any?) {
        session.swapEndpoints()
        adoptChangedEndpoints()
    }

    /// Every path that changes an endpoint funnels here, because the toolbar's Source and Target
    /// titles are rendered once and do not observe the session. Swap used to leave them naming the
    /// old pair while the strip and the subtitle had already flipped, so the toolbar pointed at the
    /// wrong database as the one about to be written to.
    private func endpointsChanged() {
        session.resetComparison()
        adoptChangedEndpoints()
    }

    private func adoptChangedEndpoints() {
        session.clearSetupErrorIfResolved()
        refreshEndpointChrome()
    }

    /// The Source and Target titles and the window subtitle are rendered rather than observed, so
    /// anything that sets an endpoint from outside this controller, loading a saved comparison from
    /// the Options popover for one, used to leave the toolbar naming the old pair. Validation runs
    /// on every event loop turn and this writes only when the pair actually changed, so the chrome
    /// follows the session wherever the change came from.
    private func refreshEndpointChrome() {
        /// Keyed on the setup generation as well as the pair, because loading a saved comparison
        /// for the pair already on screen, or changing a matching option, resets the session
        /// without changing either endpoint id. Without the generation the promised reload never
        /// started and the pane sat empty.
        let rendered = "\(session.source?.id ?? "")\u{1F}\(session.target?.id ?? "")\u{1F}\(session.setupGeneration)"
        guard renderedEndpoints != rendered else { return }
        renderedEndpoints = rendered
        endpointMenus.refreshTitles()
        updateSubtitle()
        syncModeControl()
        /// A new pair in data mode needs its table list, whoever set the pair. Loading a saved
        /// comparison from the Options popover reaches the session without passing through this
        /// controller at all, so the list has to follow the pair rather than the call site, and one
        /// call site rather than several is what keeps two reads of it from starting at once.
        runner.loadDataPlans()
    }

    @objc internal func showOptions(_ sender: Any?) {
        presentOptionsSheet()
    }

    @objc internal func stopComparison(_ sender: Any?) {
        session.stopRunningWork()
    }

    /// Edit > Find > Find… already owns Command F and routes by nil target, so the Compare window
    /// answers that command rather than declaring a second binding for the same idea: two menu
    /// items sharing a key equivalent leaves one of them permanently dead.
    /// `beginSearchInteraction` is AppKit's own entry point, and it works even once the item has
    /// been clipped into the overflow menu.
    @objc internal func performFind(_ sender: Any?) {
        searchToolbarItem?.beginSearchInteraction()
    }

    @objc private func modeChanged(_ sender: NSSegmentedControl) {
        let index = sender.selectedSegment
        guard CompareSyncMode.allCases.indices.contains(index) else { return }
        adopt(CompareSyncMode.allCases[index])
    }

    @objc private func modePicked(_ sender: NSMenuItem) {
        guard let raw = sender.representedObject as? String,
              let mode = CompareSyncMode(rawValue: raw) else { return }
        adopt(mode)
    }

    private func adopt(_ mode: CompareSyncMode) {
        guard session.mode != mode else { return }
        session.mode = mode
        session.resetComparison(keepingTableScopes: true)
        refreshEndpointChrome()
    }

    @objc internal func groupByChosen(_ sender: NSMenuItem) {
        guard let raw = sender.representedObject as? String,
              let grouping = CompareGrouping(rawValue: raw) else { return }
        session.grouping = grouping
    }

    @objc private func searchChanged(_ sender: NSSearchField) {
        session.searchText = sender.stringValue
    }

    /// `NSWindow.subtitle` is "a secondary line of text that appears in the title bar": contextual
    /// identity for the window, on the row it shares with toolbar items. It carried the whole
    /// direction sentence, which restated the status strip word for word and spent titlebar width
    /// the HIG reserves for controls. `WindowTitleResolver`, the app's own rule for every other
    /// window, puts the compact scope binding there and nothing else.
    private func updateSubtitle() {
        guard let source = session.source, let target = session.target else {
            window?.subtitle = ""
            return
        }
        window?.subtitle = String(
            format: String(localized: "%1$@ → %2$@"),
            source.scopeDescription, target.scopeDescription
        )
    }

    // MARK: - Validation

    /// Every toolbar item is also a menu-bar command, so both validate here. The HIG requires the
    /// menu-bar mirror; this is the single place that decides whether either is available.
    internal func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        if item.action == #selector(groupByChosen(_:)), let menuItem = item as? NSMenuItem {
            menuItem.state = (menuItem.representedObject as? String) == session.grouping.rawValue ? .on : .off
        }
        syncPrimaryItem()
        let reason = disabledReason(for: item.action)
        describe(item, reason: reason)
        syncModeControl()
        refreshEndpointChrome()
        return reason == nil
    }

    private func disabledReason(for action: Selector?) -> String? {
        switch action {
        case #selector(runComparison(_:)):
            return session.compareDisabledReason
        case #selector(generateScript(_:)):
            return session.scriptDisabledReason
        case #selector(applyToTarget(_:)):
            return session.applyDisabledReason
        case #selector(performPrimaryAction(_:)):
            return currentPrimaryAction == .apply ? session.applyDisabledReason : session.compareDisabledReason
        case #selector(groupByChosen(_:)):
            return nil
        case #selector(swapEndpoints(_:)):
            guard session.canSwap else { return String(localized: "Choose a source or a target first.") }
            return session.isBusy ? String(localized: "A comparison is already running.") : nil
        case #selector(stopComparison(_:)):
            return session.isBusy ? nil : String(localized: "Nothing is running.")
        case #selector(performFind(_:)):
            return searchToolbarItem == nil ? String(localized: "The filter field is not in the toolbar.") : nil
        case #selector(saveComparison(_:)):
            if session.isBusy { return String(localized: "A run is already in progress.") }
            guard session.source != nil, session.target != nil else {
                return String(localized: "Choose a source and a target first.")
            }
            return nil
        default:
            return nil
        }
    }

    /// The tooltip is the reason when there is one and the item's purpose when there is not, which
    /// is what the HIG means by a tooltip carrying "different text for a control's different
    /// states" rather than repeating the control's name.
    private func describe(_ item: any NSValidatedUserInterfaceItem, reason: String?) {
        guard let toolbarItem = item as? NSToolbarItem else { return }
        /// An identifier with no purpose of its own keeps whatever tooltip it was built with. The
        /// Source and Target items carry the unshortened scope there, and blanking it would undo
        /// the only place the full path is still readable.
        guard let text = reason ?? purpose(of: toolbarItem.itemIdentifier) else { return }
        toolbarItem.toolTip = text
    }

    private func purpose(of identifier: NSToolbarItem.Identifier) -> String? {
        switch identifier {
        case .compareRun:
            return currentPrimaryAction == .apply
                ? String(localized: "Run the script against the target")
                : String(localized: "Compare the two databases")
        case .compareSwap: return String(localized: "Make the target the source and the source the target")
        default: return nil
        }
    }

    // MARK: - Sheets

    /// Apply builds the script itself when there is not one yet, so the sheet that reviews it is
    /// one press from a finished comparison. Generate Script stays for a user who wants to read the
    /// SQL, or copy it, without going near the sheet.
    private func presentApplySheet() {
        guard session.canApply else { return }
        guard session.statements.isEmpty else { return showApplySheet() }
        /// The pickers stay live while the script builds, so the setup can move under the build.
        /// Opening the sheet then would label it with the new target and offer the old script to
        /// run against it. The generation the build started at is what says whether that happened.
        let generation = session.setupGeneration
        Task { [runner] in
            guard await runner.buildScriptIfNeeded(), session.isCurrent(generation) else { return }
            showApplySheet()
        }
    }

    private func showApplySheet() {
        guard let window else { return }
        let sheet = NSHostingController(
            rootView: CompareApplySheetView(session: session) { [weak self] choice in
                guard let self else { return }
                self.dismissSheet()
                guard choice == .apply else { return }
                self.runner.apply()
            }
            .environment(\.appServices, .live)
        )
        sheet.sizingOptions = [.preferredContentSize]
        window.contentViewController?.presentAsSheet(sheet)
    }

    // A sheet, not a popover: the options are a long form (HIG Popovers: avoid making a popover too big).
    private func presentOptionsSheet() {
        presentDialog(CompareOptionsSheet(session: session) { [weak self] in self?.dismissSheet() })
    }

    private func presentDialog<Content: View>(_ content: Content) {
        guard let window, window.attachedSheet == nil else {
            NSSound.beep()
            return
        }
        let sheet = NSHostingController(rootView: content.environment(\.appServices, .live))
        sheet.sizingOptions = [.preferredContentSize]
        window.contentViewController?.presentAsSheet(sheet)
    }

    private func dismissSheet() {
        guard let sheet = window?.contentViewController?.presentedViewControllers?.last else { return }
        window?.contentViewController?.dismiss(sheet)
    }

    // MARK: - NSWindowDelegate

    // Asked as a sheet, so the window closes again once the answer is yes.
    internal func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard !isCloseApproved,
              let work = CompareSyncRunRegistry.runningWork(for: session),
              let prompt = RunningWorkPrompt.make(action: .close, work: [work]) else { return true }
        Task { [weak self, weak sender] in
            guard await RunningWorkApproval.confirm(prompt, window: sender), let self else { return }
            self.isCloseApproved = true
            self.session.cancelRunningWork()
            sender?.performClose(nil)
        }
        return false
    }

    // Sheets first: a window closed under one leaves the sheet on screen with nothing behind it.
    private func closeWithoutAsking() {
        isCloseApproved = true
        guard let window else { return }
        for presented in window.contentViewController?.presentedViewControllers ?? [] {
            window.contentViewController?.dismiss(presented)
        }
        if let sheet = window.attachedSheet {
            window.endSheet(sheet)
        }
        window.close()
    }

    internal func windowDidFailToEnterFullScreen(_ window: NSWindow) {
        (window as? ContentWindow)?.fullScreenEntryDidFail()
    }

    internal func windowWillClose(_ notification: Notification) {
        // Stays listed until the run itself ends: a statement already sent can still be writing.
        session.cancelRunningWork()
        Self.controllers = Self.controllers.filter { $0.value !== self }
    }
}
