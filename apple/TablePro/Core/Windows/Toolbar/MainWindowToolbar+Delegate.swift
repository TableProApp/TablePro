//
//  MainWindowToolbar+Delegate.swift
//  TablePro
//

import AppKit
import os

extension MainWindowToolbar {
    // A new item on every call: measured on macOS 27, a cached instance dragged in from Customize Toolbar arrived with
    // the `isHidden` the context had given it, took its slot and drew nothing.
    internal func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        Self.lifecycleLogger.info(
            "[open] toolbar delegate buildItem id=\(itemIdentifier.rawValue, privacy: .public) hasCoordinator=\(self.coordinator != nil)"
        )
        guard let item = buildItem(itemIdentifier) else { return nil }
        applyVisibilityPriority(to: item)
        return item
    }

    // Measured, opening and closing the palette without a change posts nothing.
    internal func toolbarWillAddItem(_ notification: Notification) {
        scheduleVisibilityReapply()
    }

    private func buildItem(_ itemIdentifier: NSToolbarItem.Identifier) -> NSToolbarItem? {
        switch itemIdentifier {
        case Self.inspector:
            // AppKit builds `.toggleInspector` itself from macOS 14. Forwarded, because an item whose explicit target does
            // not respond to its selector stays disabled after a validation pass, measured.
            guard #unavailable(macOS 14.0) else { return nil }
            return menuOnlyItem(
                id: itemIdentifier,
                label: String(localized: "Inspector"),
                symbol: "sidebar.trailing",
                action: #selector(forwardToggleInspector(_:)),
                shortcut: .toggleInspector,
                description: String(localized: "Show or hide the inspector")
            )
        case Self.activity:
            return makeActivityItem()
        case Self.viewSwitcher:
            return makeViewSwitcherItem()
        case Self.run:
            return makeRunItem()
        case Self.stop:
            return makeStopItem()
        case Self.refresh:
            return makeRefreshItem()
        case Self.saveChanges:
            return makeSaveChangesItem()
        case Self.backForwardGroup:
            // `isNavigational` puts the pair on the leading edge of the title area, as Finder and Safari do. Both stay
            // installed and dim the direction with nowhere to go, as Xcode, Finder and System Settings do.
            let group = makeNativeGroup(
                id: itemIdentifier,
                label: String(localized: "Navigation"),
                subitems: [makeNavigateBackItem(), makeNavigateForwardItem()]
            )
            group.isNavigational = true
            return group
        case Self.results:
            let item = menuOnlyItem(
                id: itemIdentifier,
                label: String(localized: "Results"),
                symbol: "rectangle.bottomhalf.inset.filled",
                action: #selector(performToggleResults(_:)),
                shortcut: .toggleResults,
                description: String(localized: "Show the results"),
                symbolProvider: { [weak self] in
                    self?.coordinator?.toolbarState.isResultsCollapsed == false
                        ? "rectangle.inset.filled"
                        : "rectangle.bottomhalf.inset.filled"
                }
            )
            (item as? StatefulToolbarItem)?.toolTipProvider = showHideToolTip(
                shortcut: .toggleResults,
                show: String(localized: "Show the results"),
                hide: String(localized: "Hide the results")
            ) { [weak self] in self?.coordinator?.commandActions?.isResultsVisible == true }
            return item
        case Self.assistant:
            let item = menuOnlyItem(
                id: itemIdentifier,
                label: String(localized: "Assistant"),
                symbol: "sparkles",
                action: #selector(performToggleAssistant(_:)),
                shortcut: .toggleAssistant,
                description: String(localized: "Show the assistant")
            )
            (item as? StatefulToolbarItem)?.toolTipProvider = showHideToolTip(
                shortcut: .toggleAssistant,
                show: String(localized: "Show the assistant"),
                hide: String(localized: "Hide the assistant")
            ) { [weak self] in self?.host?.isAssistantVisible == true }
            return item
        case Self.filter:
            let item = menuOnlyItem(
                id: itemIdentifier,
                label: String(localized: "Filter"),
                symbol: "line.3.horizontal.decrease.circle",
                action: #selector(performToggleFilters(_:)),
                shortcut: .toggleFilters,
                description: String(localized: "Show the filter bar"),
                symbolProvider: { [weak self] in
                    self?.coordinator?.tabManager.selectedTab?.filterState.isFiltering == true
                        ? "line.3.horizontal.decrease.circle.fill"
                        : "line.3.horizontal.decrease.circle"
                }
            )
            (item as? StatefulToolbarItem)?.toolTipProvider = showHideToolTip(
                shortcut: .toggleFilters,
                show: String(localized: "Show the filter bar"),
                hide: String(localized: "Hide the filter bar")
            ) { [weak self] in self?.coordinator?.commandActions?.isFilterBarVisible == true }
            return item
        case Self.exportTables:
            return makeExportItem()
        case Self.importTables:
            return makeImportItem()
        case Self.addRow:
            return makeAddRowItem()
        case Self.restorePreviousValues:
            return makeRestorePreviousValuesItem()
        case Self.newTab:
            return makeNewTabItem()
        case Self.quickSwitcher:
            return makeQuickSwitcherItem()
        case Self.supportTablePro:
            return makeSupportItem()
        case Self.debugContinue, Self.debugStepOver, Self.debugStepInto, Self.debugStepOut, Self.debugStop:
            // Answering nil while the module is off is what prunes the controls from a saved arrangement.
            guard debugItemsEnabled() else { return nil }
            return makeDebugItem(itemIdentifier)
        default:
            return nil
        }
    }
}
