//
//  ToolbarViewSwitcherItem.swift
//  TablePro
//

import AppKit

// Finder's view switcher: one segment per view the selected tab offers. A custom view rather than the
// `NSToolbarItemGroup` constructor, because that control's segments are fixed when it is made and these follow the tab.
@MainActor
internal final class ToolbarViewSwitcherItem: NSToolbarItem {
    internal var stateProvider: (@MainActor () -> ToolbarViewSwitcherState)?
    internal var onSelect: (@MainActor (ResultsViewMode) -> Void)?

    private let control = NSSegmentedControl()
    private let overflowMenu = NSMenu()
    private var modes: [ResultsViewMode] = []
    private var state = ToolbarViewSwitcherState.empty

    override internal init(itemIdentifier: NSToolbarItem.Identifier) {
        super.init(itemIdentifier: itemIdentifier)
        let label = String(localized: "View")
        self.label = label
        paletteLabel = label
        control.trackingMode = .selectOne
        control.target = self
        control.action = #selector(segmentChosen(_:))
        // Toolbar segmented controls already get macOS 26's neutral glass selection, so leave their bezel color unset.
        control.adoptTabsRole(inToolbar: true)
        control.setCellAccessibilityLabel(label)
        view = control

        overflowMenu.autoenablesItems = false
        overflowMenu.delegate = self
        let entry = NSMenuItem(title: label, action: nil, keyEquivalent: "")
        entry.submenu = overflowMenu
        menuFormRepresentation = entry

        // The palette and a first draw before any tab show the table set, the widest a connection opens with.
        rebuild(ToolbarViewSwitcherState.baseModes(for: .table) ?? [])
        apply(ToolbarViewSwitcherState(modes: modes, selected: nil, isEnabled: false))
    }

    override internal func validate() {
        guard let next = stateProvider?() else { return }
        apply(next)
    }

    internal func refreshShortcutHints() {
        let keyboard = AppSettingsManager.shared.keyboard
        for (index, mode) in modes.enumerated() {
            control.setToolTip(keyboard.shortcutHint(mode.helpTag, for: mode.shortcutAction), forSegment: index)
        }
        for item in overflowMenu.items {
            guard let mode = Self.mode(of: item) else { continue }
            MenuItemFactory.apply(shortcut: mode.shortcutAction, keyboard: keyboard, to: item)
        }
    }

    // An empty state keeps the last segments, dimmed: below macOS 15 the item cannot hide, and it must not reflow.
    private func apply(_ next: ToolbarViewSwitcherState) {
        if !next.modes.isEmpty, next.modes != modes {
            rebuild(next.modes)
        }
        state = next
        control.isEnabled = next.isEnabled
        let selectedIndex = next.selected.flatMap { modes.firstIndex(of: $0) } ?? -1
        if control.selectedSegment != selectedIndex {
            control.selectedSegment = selectedIndex
        }
        mark(overflowMenu)
    }

    private func mark(_ menu: NSMenu) {
        for item in menu.items {
            item.isEnabled = state.isEnabled
            item.state = Self.mode(of: item) == state.selected ? .on : .off
        }
    }

    private func rebuild(_ newModes: [ResultsViewMode]) {
        modes = newModes
        control.segmentCount = newModes.count
        overflowMenu.removeAllItems()
        for (index, mode) in newModes.enumerated() {
            control.setImage(
                NSImage(systemSymbolName: mode.symbolName, accessibilityDescription: mode.displayName),
                forSegment: index
            )
            control.setWidth(0, forSegment: index)
            let item = NSMenuItem(title: mode.displayName, action: #selector(menuChosen(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = mode.rawValue
            overflowMenu.addItem(item)
        }
        refreshShortcutHints()
    }

    @objc private func segmentChosen(_ sender: NSSegmentedControl) {
        guard modes.indices.contains(sender.selectedSegment) else { return }
        choose(modes[sender.selectedSegment])
    }

    @objc private func menuChosen(_ sender: NSMenuItem) {
        guard let mode = Self.mode(of: sender) else { return }
        // NSToolbar validates only visible items, so an overflowed switcher may hold a view the tab has since left.
        validate()
        choose(mode)
    }

    private func choose(_ mode: ResultsViewMode) {
        guard state.isEnabled, mode != state.selected else { return }
        onSelect?(mode)
        // The tab's mode is the truth: a refused switch puts the old segment back.
        validate()
    }

    private static func mode(of item: NSMenuItem) -> ResultsViewMode? {
        (item.representedObject as? String).flatMap(ResultsViewMode.init(rawValue:))
    }
}

extension ToolbarViewSwitcherItem: NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        validate()
        mark(menu)
    }
}
