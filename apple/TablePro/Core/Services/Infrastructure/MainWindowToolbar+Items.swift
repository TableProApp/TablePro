//
//  MainWindowToolbar+Items.swift
//  TablePro
//

import AppKit
import TableProConnectionLibrary
import TableProPluginKit

extension MainWindowToolbar {
    // MARK: - Item Builders

    // The driver's own query language, so the tooltip says "Preview MQL" on MongoDB.
    var previewDescription: String {
        let language = coordinator.map {
            PluginManager.shared.queryLanguageName(for: $0.toolbarState.databaseType)
        } ?? String(localized: "SQL")
        return String(format: String(localized: "Preview %@"), language)
    }

    // A connection with no coordinator (never up, failed, lost) is still named by the pane, so the toolbar names it too.
    var workspaceConnection: DatabaseConnection? {
        guard coordinator == nil else { return nil }
        return windowController?.workspaces.selected?.connection
    }

    // From the session while one is left, else the record, so a window whose connection went away does not claim Silent.
    var safeModeStatus: SafeModeStatus {
        if let status = coordinator?.safeModeStatus { return status }
        guard let connection = workspaceConnection else { return SafeModeStatus(level: .silent, floor: nil) }
        let saved = AgentModeSafeModeFloor.status(for: connection)
        guard let level = DatabaseManager.shared.session(for: connection.id)?.safeModeLevel else { return saved }
        return SafeModeStatus(level: level, floor: saved.floor)
    }

    // `refreshCommitVerb(for:)` keeps a live item in step, from the same tab kind.
    var commitVerb: String {
        ToolbarContextResolver.commitVerb(for: coordinator?.tabManager.selectedTab?.tabType)
    }

    // What the driver calls the thing a connection browses, so the menu reads "Keyspace" on Cassandra.
    var containerEntityName: String {
        coordinator.map {
            PluginManager.shared.containerEntityName(for: $0.toolbarState.databaseType)
        } ?? String(localized: "Database")
    }

    var currentActivity: ToolbarActivity {
        let connectionStatus = host?.selectedConnectionStatus ?? .notConnected
        let connectionAction = host?.menuConnectionAction
        guard let coordinator else {
            guard let connection = workspaceConnection else { return .empty }
            return ToolbarActivity.resolve(
                connection: connectionStatus,
                isExecuting: false,
                executionStartedAt: nil,
                switchable: [],
                isFileBased: false,
                database: nil,
                schema: nil,
                safeMode: safeModeStatus,
                environment: ConnectionEnvironment.stored(in: connection.additionalFields),
                connectionAction: connectionAction
            )
        }
        let state = coordinator.toolbarState
        let type = state.databaseType
        let tabId = coordinator.tabManager.selectedTab?.id
        let execution = coordinator.tabExecution
        let session = DatabaseManager.shared.activeSessions[coordinator.connectionId]
        return ToolbarActivity.resolve(
            connection: connectionStatus,
            switchingTo: Self.databaseSwitchTarget(
                status: connectionStatus,
                session: session,
                windowIsSwitching: coordinator.browseCursorCoordinator.pendingRequest != nil
            ),
            isExecuting: tabId.map { execution.isBusy($0) } ?? false,
            executionStartedAt: tabId.flatMap { execution.startedAt($0) },
            switchable: PluginManager.shared.switchableContainers(for: type),
            isFileBased: PluginManager.shared.connectionMode(for: type) == .fileBased,
            database: coordinator.activityContainer(.database).flatMap { $0.isEmpty ? nil : $0 }.map {
                ToolbarActivity.Scope(entityName: PluginManager.shared.containerEntityName(for: type), name: $0)
            },
            schema: coordinator.activityContainer(.schema).map {
                ToolbarActivity.Scope(entityName: PluginManager.shared.schemaEntityName(for: type), name: $0)
            },
            safeMode: safeModeStatus,
            environment: ConnectionEnvironment.stored(in: (session?.connection ?? coordinator.connection).additionalFields),
            connectionAction: connectionAction,
            runLocked: coordinator.runLockedContainers
        )
    }

    // A first connect also reads connected while its session still says connecting, so only this window's own switch
    // counts. `moveSessionOntoDatabase` names the target on the session before it redials.
    static func databaseSwitchTarget(
        status: ConnectionDisplayStatus,
        session: ConnectionSession?,
        windowIsSwitching: Bool
    ) -> String? {
        guard windowIsSwitching, case .connected = status, let session, session.recovery == nil,
              case .connecting = session.reportedStatus else { return nil }
        let target = session.connection.database
        return target.isEmpty ? nil : target
    }

    var currentViewSwitcherState: ToolbarViewSwitcherState {
        let context = validationContext()
        guard context.hasSelectedWorkspace, let actions = coordinator?.commandActions else { return .empty }
        return ToolbarViewSwitcherState.resolve(
            tabKind: context.tabKind,
            availableModes: actions.availableResultsViewModes,
            selected: actions.resultsViewMode
        )
    }

    func makeActivityItem() -> NSToolbarItem {
        let item = ToolbarActivityItem(
            itemIdentifier: Self.activity,
            databaseMenuDelegate: databaseMenuDelegate,
            schemaMenuDelegate: schemaMenuDelegate,
            safeModeMenuDelegate: safeModeMenuDelegate
        )
        item.activityProvider = { [weak self] in self?.currentActivity ?? .empty }
        item.onStatusAction = { [weak self] in self?.host?.retryConnection() }
        item.onShowDetails = { [weak self] anchor in self?.host?.showConnectionActivity(from: anchor) }
        item.validate()
        return item
    }

    func makeViewSwitcherItem() -> NSToolbarItem {
        let item = ToolbarViewSwitcherItem(itemIdentifier: Self.viewSwitcher)
        item.stateProvider = { [weak self] in self?.currentViewSwitcherState ?? .empty }
        item.onSelect = { [weak self] mode in self?.coordinator?.commandActions?.setResultsViewMode(mode) }
        return item
    }

    func makeRunItem() -> NSToolbarItem {
        let item = menuOnlyItem(
            id: Self.run,
            label: String(localized: "Run"),
            symbol: "play.fill",
            action: #selector(performRun(_:)),
            shortcut: .executeQuery,
            description: String(localized: "Run the query")
        )
        (item as? StatefulToolbarItem)?.titlesWhenProminent = false
        (item as? StatefulToolbarItem)?.prominenceProvider = prominence(of: Self.run)
        (item as? StatefulToolbarItem)?.toolTipProvider = { [weak self] in
            guard let self else { return "" }
            let context = self.validationContext()
            return QueryCommandAvailability.runHint(
                base: self.shortcutHint(for: Self.run),
                isConnected: context.isConnected,
                hasQueryText: context.hasQueryText,
                isExecuting: context.isQueryExecuting
            )
        }
        return item
    }

    func makeStopItem() -> NSToolbarItem {
        let item = menuOnlyItem(
            id: Self.stop,
            label: String(localized: "Stop"),
            symbol: "stop.fill",
            action: #selector(performStop(_:)),
            shortcut: .cancelQuery,
            description: String(localized: "Stop the running query")
        )
        (item as? StatefulToolbarItem)?.toolTipProvider = { [weak self] in
            guard let self else { return "" }
            let context = self.validationContext()
            return QueryCommandAvailability.stopHint(
                base: self.shortcutHint(for: Self.stop),
                isExecuting: context.isQueryExecuting,
                isStoppable: context.isQueryStoppable
            )
        }
        return item
    }

    // A menu filled by its delegate when it opens. `NSMenu.delegate` is weak, so the toolbar keeps the delegate.
    private func menu(delegate: any NSMenuDelegate) -> NSMenu {
        let menu = NSMenu()
        menu.delegate = delegate
        return menu
    }

    private func enablement(of identifier: NSToolbarItem.Identifier) -> @MainActor () -> Bool {
        { [weak self] in
            guard let self else { return false }
            return ToolbarContextResolver.isEnabled(identifier, context: self.validationContext())
        }
    }

    private func prominence(of identifier: NSToolbarItem.Identifier) -> @MainActor () -> Bool {
        { [weak self] in
            guard let self else { return false }
            return ToolbarContextResolver.prominentItem(for: self.validationContext()) == identifier
        }
    }

    func makeNewTabItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.newTab,
            label: String(localized: "New Tab"),
            symbol: "plus.rectangle",
            action: #selector(performNewTab(_:)),
            shortcut: .newTab,
            description: String(localized: "Open a new query tab")
        )
    }

    // The sponsor heart in its pink, the one color in the toolbar that is not the system's: it asks to be noticed by
    // someone who has not paid. The first item to overflow when the window narrows.
    func makeSupportItem() -> NSToolbarItem {
        let label = String(localized: "Support TablePro")
        let action = #selector(performShowSupport(_:))
        let item = NSToolbarItem(itemIdentifier: Self.supportTablePro)
        item.label = label
        item.paletteLabel = label
        item.toolTip = String(localized: "Buy a license or sponsor TablePro on GitHub")
        item.image = NSImage(systemSymbolName: "heart.fill", accessibilityDescription: label)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(hierarchicalColor: .systemPink))
        item.isBordered = true
        item.target = self
        item.action = action
        item.visibilityPriority = .low
        bindMenuForm(action: action, to: Self.supportTablePro)
        let menuItem = NSMenuItem(title: label, action: action, keyEquivalent: "")
        menuItem.target = self
        menuItem.image = item.image
        item.menuFormRepresentation = menuItem
        if #available(macOS 15.0, *) {
            item.isHidden = !showsSupportItem
        }
        return item
    }

    func makeQuickSwitcherItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.quickSwitcher,
            label: String(localized: "Open Quickly"),
            symbol: "magnifyingglass",
            action: #selector(performOpenQuickSwitcher(_:)),
            shortcut: .quickSwitcher,
            description: String(localized: "Open a table or query by name")
        )
    }

    func makeRefreshItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.refresh,
            label: String(localized: "Refresh"),
            symbol: "arrow.clockwise",
            action: #selector(performRefresh(_:)),
            shortcut: .refresh,
            description: String(localized: "Reload this tab from the database")
        )
    }

    // The HIG's unlabeled chevrons; `backward` and `forward` mirror in a right-to-left layout, `left` and `right` do not.
    func makeNavigateBackItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.navigateBack,
            label: String(localized: "Back"),
            symbol: "chevron.backward",
            action: #selector(performNavigateBack(_:)),
            shortcut: .navigateBack,
            description: String(localized: "Show the previous table")
        )
    }

    func makeNavigateForwardItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.navigateForward,
            label: String(localized: "Forward"),
            symbol: "chevron.forward",
            action: #selector(performNavigateForward(_:)),
            shortcut: .navigateForward,
            description: String(localized: "Show the next table")
        )
    }

    // The overflow entry carries no image: a check in a menu row is the mark of an item that is on.
    func makeSaveChangesItem() -> NSToolbarItem {
        let item = menuOnlyItem(
            id: Self.saveChanges,
            label: commitVerb,
            symbol: ToolbarSymbols.commit,
            action: #selector(performSaveChanges(_:)),
            shortcut: .saveChanges
        )
        item.menuFormRepresentation?.image = nil
        (item as? StatefulToolbarItem)?.prominenceProvider = prominence(of: Self.saveChanges)
        (item as? StatefulToolbarItem)?.prominentTitleProvider = { [weak self] in
            ToolbarContextResolver.commitTitle(
                for: self?.validationContext().tabKind,
                changeCount: self?.coordinator?.toolbarState.pendingChangeCount
            )
        }
        return item
    }

    func makeAddRowItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.addRow,
            label: String(localized: "Add Row"),
            symbol: "plus",
            action: #selector(performAddRow(_:)),
            shortcut: .addRow,
            description: String(localized: "Add a row to this table")
        )
    }

    // Enabled without a license: someone who just saved the wrong thing has to find it to see what it is worth.
    func makeRestorePreviousValuesItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.restorePreviousValues,
            label: String(localized: "Restore Previous Values"),
            symbol: "clock.arrow.circlepath",
            action: #selector(performRestorePreviousValues(_:)),
            shortcut: .restorePreviousValues,
            description: String(localized: "Restore the previous values of a save")
        )
    }

    func makeExportItem() -> NSToolbarItem {
        menuOnlyItem(
            id: Self.exportTables,
            label: String(localized: "Export"),
            symbol: "square.and.arrow.up",
            action: #selector(performExport(_:)),
            shortcut: .export,
            description: String(localized: "Export data to a file")
        )
    }

    // Measured on macOS 27, an `NSMenuToolbarItem` overflows as an entry titled with its label over this same menu.
    func makeImportItem() -> NSToolbarItem {
        let label = String(localized: "Import")
        let item = StatefulMenuToolbarItem(itemIdentifier: Self.importTables)
        item.label = label
        item.paletteLabel = label
        item.isBordered = true
        item.image = NSImage(systemSymbolName: "square.and.arrow.down", accessibilityDescription: label)
        item.isEnabledProvider = enablement(of: Self.importTables)
        item.menu = menu(delegate: importFormatMenuDelegate)
        bindShortcut(.importData, description: String(localized: "Import data from a file"), to: item)
        return item
    }

    func makeDebugItem(_ identifier: NSToolbarItem.Identifier) -> NSToolbarItem? {
        switch identifier {
        case Self.debugContinue:
            return menuOnlyItem(
                id: identifier,
                label: String(localized: "Continue"),
                symbol: "play",
                action: #selector(performDebugContinue(_:)),
                shortcut: .debugContinue
            )
        case Self.debugStepOver:
            return menuOnlyItem(
                id: identifier,
                label: String(localized: "Step Over"),
                symbol: "arrow.uturn.forward",
                action: #selector(performDebugStepOver(_:)),
                shortcut: .debugStepOver
            )
        case Self.debugStepInto:
            return menuOnlyItem(
                id: identifier,
                label: String(localized: "Step Into"),
                symbol: "arrow.down.to.line",
                action: #selector(performDebugStepInto(_:)),
                shortcut: .debugStepInto
            )
        case Self.debugStepOut:
            return menuOnlyItem(
                id: identifier,
                label: String(localized: "Step Out"),
                symbol: "arrow.up.to.line",
                action: #selector(performDebugStepOut(_:)),
                shortcut: .debugStepOut
            )
        case Self.debugStop:
            return menuOnlyItem(
                id: identifier,
                label: String(localized: "Stop"),
                symbol: "stop",
                action: #selector(performDebugStop(_:)),
                description: String(localized: "Stop Debugging")
            )
        default:
            return nil
        }
    }

    // MARK: - Helpers

    // Safari's and Mail's show and hide items name what a click does now, as the View menu's title does.
    func showHideToolTip(
        shortcut: ShortcutAction,
        show: String,
        hide: String,
        isShown: @escaping @MainActor () -> Bool
    ) -> @MainActor () -> String {
        { AppSettingsManager.shared.keyboard.shortcutHint(isShown() ? hide : show, for: shortcut) }
    }

    // The label is what the palette and the overflow menu show, so it stays short; the tooltip says what the item does
    // and which key runs it.
    func menuOnlyItem(
        id: NSToolbarItem.Identifier,
        label: String,
        symbol: String,
        action: Selector,
        shortcut: ShortcutAction? = nil,
        description: String? = nil,
        symbolProvider: (@MainActor () -> String)? = nil
    ) -> NSToolbarItem {
        let item = StatefulToolbarItem(itemIdentifier: id)
        item.label = label
        item.paletteLabel = label
        item.target = self
        item.action = action
        item.autovalidates = true
        item.isBordered = true
        item.symbolAccessibilityDescription = label
        item.symbolProvider = symbolProvider ?? { symbol }
        bindMenuForm(action: action, to: id)

        let menuItem = NSMenuItem(title: label, action: action, keyEquivalent: "")
        menuItem.target = self
        menuItem.image = item.image
        item.menuFormRepresentation = menuItem

        bindShortcut(shortcut, description: description ?? label, to: item)
        return item
    }

    // With real subitems and no `view`, AppKit draws the group, follows the display mode and overflows it.
    func makeNativeGroup(
        id: NSToolbarItem.Identifier,
        label: String,
        subitems: [NSToolbarItem]
    ) -> NSToolbarItemGroup {
        let group = NSToolbarItemGroup(itemIdentifier: id)
        group.label = label
        group.paletteLabel = label
        group.controlRepresentation = .automatic
        group.subitems = subitems
        return group
    }

    // The HIG keeps trailing items at every width and lets the centre collapse first, so the commands rise above the
    // activity area, which stays at Standard. An item that can be the prominent action sets its own priority.
    func applyVisibilityPriority(to item: NSToolbarItem) {
        guard item.itemIdentifier != Self.activity, item.itemIdentifier != Self.supportTablePro else { return }
        if let stateful = item as? StatefulToolbarItem, stateful.prominenceProvider != nil { return }
        item.visibilityPriority = .high
    }
}
