//
//  FieldDrivenList.swift
//  TablePro
//

import AppKit
import SwiftUI

internal struct FieldDrivenListSection<Item: Identifiable>: Identifiable {
    internal let id: String
    internal let title: String?
    internal let items: [Item]

    internal init(id: String, title: String? = nil, items: [Item]) {
        self.id = id
        self.title = title
        self.items = items
    }
}

internal struct FieldDrivenMenuItem {
    internal let title: String
    internal let isSeparator: Bool
    internal let isEnabled: Bool
    // A checkmark: how a picker-shaped command says which option is already chosen.
    internal let isOn: Bool
    internal let submenu: [FieldDrivenMenuItem]
    // Shown with Command, so a shortcut the list answers is written where people look for it.
    internal var keyEquivalent = ""
    internal let action: () -> Void

    internal init(
        title: String,
        isEnabled: Bool = true,
        isOn: Bool = false,
        keyEquivalent: String = "",
        action: @escaping () -> Void
    ) {
        self.title = title
        self.isSeparator = false
        self.isEnabled = isEnabled
        self.isOn = isOn
        self.submenu = []
        self.keyEquivalent = keyEquivalent
        self.action = action
    }

    internal init(title: String, submenu: [FieldDrivenMenuItem]) {
        self.title = title
        self.isSeparator = false
        self.isEnabled = !submenu.isEmpty
        self.isOn = false
        self.submenu = submenu
        self.action = {}
    }

    private init() {
        self.title = ""
        self.isSeparator = true
        self.isEnabled = false
        self.isOn = false
        self.submenu = []
        self.action = {}
    }

    internal static var separator: FieldDrivenMenuItem { FieldDrivenMenuItem() }
}

// A list's context menu as the items of a pull-down beside it, so the two never drift apart.
internal struct FieldDrivenMenuItems: View {
    internal let items: [FieldDrivenMenuItem]

    internal var body: some View {
        ForEach(Array(items.enumerated()), id: \.offset) { _, item in
            if item.isSeparator {
                Divider()
            } else if !item.submenu.isEmpty {
                Menu(item.title) { FieldDrivenMenuItems(items: item.submenu) }
            } else if item.isOn {
                Toggle(item.title, isOn: Binding(get: { true }, set: { _ in item.action() }))
            } else {
                Button(item.title, action: item.action)
                    .disabled(!item.isEnabled)
            }
        }
    }
}

// The field keeps focus while the list draws its highlight emphasized, as Open Quickly does; a SwiftUI List can't.
internal struct FieldDrivenList<Item: Identifiable, Row: View>: NSViewRepresentable where Item.ID: Hashable {
    internal let sections: [FieldDrivenListSection<Item>]
    @Binding internal var selection: Set<Item.ID>
    internal let accessibilityLabel: String
    internal var allowsMultipleSelection: Bool = false
    internal var rowHeight: CGFloat = 28
    internal var usesSourceListStyle: Bool = false
    // A chooser commits on one click, a browser on a double-click; the list decides which.
    internal var onSingleClickAction: ((Item.ID) -> Void)?
    internal var onPrimaryAction: (Item.ID) -> Void = { _ in }
    // Command-Return, for a list whose rows have a second action beside opening.
    internal var onAlternateAction: ((Item.ID) -> Void)?
    internal var menuItems: ((Set<Item.ID>) -> [FieldDrivenMenuItem])?
    // A browser takes focus to be arrowed through; a chooser leaves focus in its field.
    internal var acceptsFocus = false
    internal var onDeleteCommand: (() -> Void)?
    internal var onCopyCommand: (() -> Void)?
    // On the table view, since an identifier on the SwiftUI wrapper never reaches it.
    internal var accessibilityIdentifier: String?
    @ViewBuilder internal let row: (Item) -> Row

    internal func makeCoordinator() -> Coordinator {
        Coordinator(owner: self)
    }

    internal func makeNSView(context: Context) -> NSScrollView {
        let tableView = FieldDrivenTableView()
        tableView.headerView = nil
        tableView.rowHeight = rowHeight
        tableView.backgroundColor = .clear
        tableView.allowsMultipleSelection = allowsMultipleSelection
        tableView.allowsEmptySelection = true
        tableView.intercellSpacing = NSSize(width: 0, height: FieldDrivenListSizing.rowSpacing)
        tableView.style = usesSourceListStyle ? .sourceList : .inset
        tableView.floatsGroupRows = false
        tableView.target = context.coordinator
        tableView.action = #selector(Coordinator.handleSingleClick)
        tableView.doubleAction = #selector(Coordinator.handleDoubleClick)
        tableView.acceptsFocus = acceptsFocus
        if let accessibilityIdentifier {
            tableView.setAccessibilityIdentifier(accessibilityIdentifier)
        }
        context.coordinator.bindKeyboardActions(to: tableView)

        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("FieldDrivenColumn"))
        column.resizingMask = .autoresizingMask
        tableView.addTableColumn(column)

        tableView.dataSource = context.coordinator
        tableView.delegate = context.coordinator
        context.coordinator.tableView = tableView

        let scrollView = NSScrollView()
        scrollView.documentView = tableView
        scrollView.hasVerticalScroller = true
        scrollView.drawsBackground = false
        scrollView.automaticallyAdjustsContentInsets = false
        return scrollView
    }

    internal func updateNSView(_ scrollView: NSScrollView, context: Context) {
        context.coordinator.apply(owner: self)
    }

    @MainActor
    internal final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        private var owner: FieldDrivenList
        private var entries: [FieldDrivenListEntry<Item>] = []
        private var isApplyingSelection = false

        internal weak var tableView: FieldDrivenTableView?

        internal init(owner: FieldDrivenList) {
            self.owner = owner
            super.init()
            entries = FieldDrivenListEntry.flatten(owner.sections)
        }

        // The closures capture the coordinator: the owner is a struct SwiftUI replaces on every update.
        internal func bindKeyboardActions(to tableView: FieldDrivenTableView) {
            tableView.onActivate = { [weak self] in
                guard let self, let id = owner.selection.first else { return }
                owner.onPrimaryAction(id)
            }
            // A list with its own Command-Return keeps the key even with nothing selected, so it never runs the editor.
            tableView.onAlternateActivate = { [weak self] in
                guard let self, let action = owner.onAlternateAction else { return false }
                if let id = owner.selection.first {
                    action(id)
                } else {
                    NSSound.beep()
                }
                return true
            }
            tableView.onDelete = { [weak self] in self?.owner.onDeleteCommand?() }
            tableView.onCopy = { [weak self] in self?.owner.onCopyCommand?() }
            tableView.rowIdentity = { [weak self] row in
                guard let self, entries.indices.contains(row) else { return nil }
                return entries[row].identity
            }
        }

        internal func apply(owner: FieldDrivenList) {
            self.owner = owner
            guard let tableView else { return }
            tableView.acceptsFocus = owner.acceptsFocus
            tableView.setAccessibilityLabel(owner.accessibilityLabel)
            let next = FieldDrivenListEntry.flatten(owner.sections)
            let identityChanged = next.map(\.identity) != entries.map(\.identity)
            entries = next
            tableView.allowsMultipleSelection = owner.allowsMultipleSelection
            tableView.rowHeight = owner.rowHeight
            if identityChanged {
                tableView.reloadData()
            } else {
                reloadItemContents(in: tableView)
            }
            syncSelection(in: tableView)
        }

        // A reload would throw away the hosted views and their animation state.
        private func reloadItemContents(in tableView: NSTableView) {
            for (index, entry) in entries.enumerated() {
                guard case .item(let item) = entry,
                      let cell = tableView.view(atColumn: 0, row: index, makeIfNecessary: false)
                        as? FieldDrivenCellView<Row> else { continue }
                cell.update(rootView: owner.row(item))
            }
        }

        private func syncSelection(in tableView: NSTableView) {
            let target = IndexSet(
                entries.enumerated().compactMap { index, entry in
                    entry.itemId.map { owner.selection.contains($0) ? index : nil } ?? nil
                }
            )
            guard tableView.selectedRowIndexes != target else { return }
            isApplyingSelection = true
            tableView.selectRowIndexes(target, byExtendingSelection: false)
            isApplyingSelection = false
            if let first = target.first {
                tableView.scrollRowToVisible(first)
            }
        }

        // MARK: - Data source

        internal func numberOfRows(in tableView: NSTableView) -> Int { entries.count }

        internal func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
            guard row < entries.count else { return nil }
            switch entries[row] {
            case .header(_, let title):
                return FieldDrivenHeaderView.make(title: title, leading: headerLeading(in: tableView, row: row))
            case .item(let item):
                let cell = tableView.makeView(
                    withIdentifier: FieldDrivenCellView<Row>.reuseIdentifier,
                    owner: self
                ) as? FieldDrivenCellView<Row> ?? FieldDrivenCellView<Row>()
                cell.update(rootView: owner.row(item))
                return cell
            }
        }

        // A source list lays a section title over the whole row and insets only the rows below it.
        private func headerLeading(in tableView: NSTableView, row: Int) -> CGFloat {
            tableView.style == .sourceList ? tableView.frameOfCell(atColumn: 0, row: row).minX : 4
        }

        // Pushed onto the row here: AppKit installs a row's cell views before the row reaches the table.
        internal func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let rowView = tableView.makeView(withIdentifier: FieldDrivenRowView.reuseIdentifier, owner: self)
                as? FieldDrivenRowView ?? FieldDrivenRowView.make()
            rowView.followsWindowKeyState = !owner.acceptsFocus
            return rowView
        }

        internal func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
            guard row < entries.count else { return false }
            return entries[row].isHeader
        }

        internal func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
            guard row < entries.count else { return false }
            return !entries[row].isHeader
        }

        internal func tableViewSelectionDidChange(_ notification: Notification) {
            guard !isApplyingSelection, let tableView else { return }
            let ids = tableView.selectedRowIndexes.compactMap { entries[$0].itemId }
            let next = Set(ids)
            guard next != owner.selection else { return }
            owner.selection = next
        }

        // MARK: - Actions

        @objc internal func handleSingleClick() {
            guard let action = owner.onSingleClickAction, let id = clickedItemId() else { return }
            action(id)
        }

        @objc internal func handleDoubleClick() {
            guard let id = clickedItemId() else { return }
            owner.onPrimaryAction(id)
        }

        private func clickedItemId() -> Item.ID? {
            guard let tableView, tableView.clickedRow >= 0, tableView.clickedRow < entries.count else { return nil }
            return entries[tableView.clickedRow].itemId
        }

        @objc private func performMenuItem(_ sender: NSMenuItem) {
            (sender.representedObject as? MenuAction)?.perform()
        }

        internal var offersMenus: Bool { owner.menuItems != nil }

        // Auto-enabling would overwrite each descriptor's own isEnabled.
        internal func menu(forRow row: Int) -> NSMenu? {
            guard let build = owner.menuItems, row >= 0, row < entries.count,
                  let id = entries[row].itemId else { return nil }
            let targets = owner.selection.contains(id) ? owner.selection : [id]
            let descriptors = build(targets)
            guard !descriptors.isEmpty else { return nil }
            return makeMenu(from: descriptors)
        }

        private func makeMenu(from descriptors: [FieldDrivenMenuItem]) -> NSMenu {
            let menu = NSMenu()
            menu.autoenablesItems = false
            for descriptor in descriptors {
                if descriptor.isSeparator {
                    menu.addItem(.separator())
                    continue
                }
                let item = NSMenuItem(title: descriptor.title, action: nil, keyEquivalent: descriptor.keyEquivalent)
                item.isEnabled = descriptor.isEnabled
                guard descriptor.submenu.isEmpty else {
                    item.submenu = makeMenu(from: descriptor.submenu)
                    menu.addItem(item)
                    continue
                }
                item.action = #selector(performMenuItem(_:))
                item.target = self
                item.state = descriptor.isOn ? .on : .off
                item.representedObject = MenuAction(descriptor.action)
                menu.addItem(item)
            }
            return menu
        }
    }

    private final class MenuAction {
        private let body: () -> Void
        init(_ body: @escaping () -> Void) { self.body = body }
        func perform() { body() }
    }
}

// A chooser's highlight stands for the field's selection, so it draws emphasized while the window is key.
internal final class FieldDrivenRowView: NSTableRowView {
    internal static let reuseIdentifier = NSUserInterfaceItemIdentifier("FieldDrivenRow")

    internal var followsWindowKeyState = false

    internal static func make() -> FieldDrivenRowView {
        let view = FieldDrivenRowView()
        view.identifier = reuseIdentifier
        return view
    }

    // In the setter: a material selection fill reconfigures only when the stored value changes.
    override internal var isEmphasized: Bool {
        get { super.isEmphasized }
        set { super.isEmphasized = followsWindowKeyState ? windowHoldsKeyboard : newValue }
    }

    private var windowHoldsKeyboard: Bool { window?.isKeyWindow ?? false }

    // Every window's key notifications, since a popover's window posts none of its own.
    override internal func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = NotificationCenter.default
        center.removeObserver(self, name: NSWindow.didBecomeKeyNotification, object: nil)
        center.removeObserver(self, name: NSWindow.didResignKeyNotification, object: nil)
        guard followsWindowKeyState else { return }
        if window != nil {
            center.addObserver(
                self,
                selector: #selector(windowKeyStateDidChange(_:)),
                name: NSWindow.didBecomeKeyNotification,
                object: nil
            )
            center.addObserver(
                self,
                selector: #selector(windowKeyStateDidChange(_:)),
                name: NSWindow.didResignKeyNotification,
                object: nil
            )
        }
        syncEmphasisWithWindow()
    }

    @objc private func windowKeyStateDidChange(_ notification: Notification) {
        syncEmphasisWithWindow()
    }

    // Moves the fill and the content in the same call; AppKit restyles only registered cells, sometimes a layout late.
    private func syncEmphasisWithWindow() {
        isEmphasized = windowHoldsKeyboard
        let style = interiorBackgroundStyle
        for case let cell as NSTableCellView in subviews where cell.backgroundStyle != style {
            cell.backgroundStyle = style
        }
    }
}

// A chooser leaves focus in its search field; a browser takes it, to be arrowed through.
internal final class FieldDrivenTableView: NSTableView, RowMenuBuildingTableView, ContextMenuRowIdentifying {
    internal var acceptsFocus = false
    internal var onActivate: (() -> Void)?
    internal var onAlternateActivate: (() -> Bool)?
    internal var onDelete: (() -> Void)?
    internal var onCopy: (() -> Void)?
    internal var rowIdentity: ((Int) -> AnyHashable?)?

    override internal var acceptsFirstResponder: Bool { acceptsFocus }

    // The key window offers a key equivalent to its views before the menu bar, so a focused list claims Command-Return
    // here; otherwise the Run menu item would run the editor's SQL instead of the selected row's.
    override internal func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard acceptsFocus, window?.firstResponder === self, event.type == .keyDown,
              event.keyCode == 36 || event.keyCode == 76,
              event.modifierFlags.intersection([.command, .shift, .option, .control]) == .command,
              let onAlternateActivate
        else { return super.performKeyEquivalent(with: event) }
        return onAlternateActivate() || super.performKeyEquivalent(with: event)
    }

    override internal func keyDown(with event: NSEvent) {
        guard acceptsFocus else {
            super.keyDown(with: event)
            return
        }

        switch event.keyCode {
        case 36, 76:
            if event.modifierFlags.intersection(.deviceIndependentFlagsMask).contains(.command) {
                if onAlternateActivate?() != true { super.keyDown(with: event) }
                return
            }
            onActivate?()
        case 51, 117:
            onDelete?()
        default:
            if !interpretPageKey(event) {
                super.keyDown(with: event)
            }
        }
    }

    // NSResponder implements neither, so neither calls super.
    override internal func scrollPageUp(_ sender: Any?) {
        enclosingScrollView?.pageUp(sender)
    }

    override internal func scrollPageDown(_ sender: Any?) {
        enclosingScrollView?.pageDown(sender)
    }

    @objc internal func copy(_ sender: Any?) {
        onCopy?()
    }

    internal var buildsRowMenus: Bool {
        (delegate as? any FieldDrivenMenuProviding)?.offersMenus ?? false
    }

    internal func contextMenuRowIdentity(_ row: Int) -> AnyHashable? {
        rowIdentity?(row)
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        showContextMenuForSelectedRow() || super.accessibilityPerformShowMenu()
    }

    // With no `menu` AppKit offers no Show Menu, and a list without menu items has none to show.
    override internal func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        guard selector == #selector(accessibilityPerformShowMenu) else { return super.isAccessibilitySelectorAllowed(selector) }
        return buildsRowMenus
    }

    // Built before the selection moves: `selectRowIndexes` skips `shouldSelectRow`, so a header row would be selected,
    // and a right-click that opens no menu would still move the selection.
    override internal func menu(for event: NSEvent) -> NSMenu? {
        let point = convert(event.locationInWindow, from: nil)
        let row = row(at: point)
        guard row >= 0,
              let provider = delegate as? (any FieldDrivenMenuProviding),
              let menu = provider.menu(forRow: row) else { return nil }
        if !selectedRowIndexes.contains(row) {
            selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        }
        return menu
    }
}

internal protocol FieldDrivenMenuProviding: AnyObject {
    @MainActor var offersMenus: Bool { get }
    @MainActor func menu(forRow row: Int) -> NSMenu?
}

extension FieldDrivenList.Coordinator: FieldDrivenMenuProviding {}

// Otherwise a click parks first responder in a cell and the table can no longer be arrowed through.
private final class FieldDrivenCellHostingView<Content: View>: NSHostingView<Content> {
    override var acceptsFirstResponder: Bool { false }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

// A hosting view centers what is narrower than it, and a row reads from its leading edge.
private struct FieldDrivenRowContent<Row: View>: View {
    let row: Row

    var body: some View {
        row.frame(maxWidth: .infinity, alignment: .leading)
    }
}

internal final class FieldDrivenCellView<Row: View>: NSTableCellView {
    internal static var reuseIdentifier: NSUserInterfaceItemIdentifier {
        NSUserInterfaceItemIdentifier("FieldDrivenCell")
    }

    private var hosting: NSHostingView<SelectionAwareRow<FieldDrivenRowContent<Row>>>?

    override internal var backgroundStyle: NSView.BackgroundStyle {
        didSet {
            guard let hosting else { return }
            let isEmphasized = SelectionAwareRow<FieldDrivenRowContent<Row>>.isEmphasized(backgroundStyle)
            guard hosting.rootView.isEmphasized != isEmphasized else { return }
            hosting.rootView.isEmphasized = isEmphasized
        }
    }

    internal func update(rootView: Row) {
        identifier = Self.reuseIdentifier
        if let hosting {
            hosting.rootView.row = FieldDrivenRowContent(row: rootView)
            return
        }
        let view = FieldDrivenCellHostingView(rootView: SelectionAwareRow(
            row: FieldDrivenRowContent(row: rootView),
            isEmphasized: SelectionAwareRow<FieldDrivenRowContent<Row>>.isEmphasized(backgroundStyle)
        ))
        view.sizingOptions = []
        view.translatesAutoresizingMaskIntoConstraints = false
        addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: leadingAnchor),
            view.trailingAnchor.constraint(equalTo: trailingAnchor),
            view.topAnchor.constraint(equalTo: topAnchor),
            view.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        hosting = view
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        showEnclosingRowContextMenu() || super.accessibilityPerformShowMenu()
    }
}

internal enum FieldDrivenHeaderView {
    internal static func make(title: String, leading: CGFloat) -> NSView {
        let label = NSTextField(labelWithString: title)
        label.font = .preferredFont(forTextStyle: .caption1)
        label.textColor = .secondaryLabelColor
        label.translatesAutoresizingMaskIntoConstraints = false

        let container = NSView()
        container.addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: leading),
            label.trailingAnchor.constraint(lessThanOrEqualTo: container.trailingAnchor),
            label.centerYAnchor.constraint(equalTo: container.centerYAnchor),
        ])
        return container
    }
}
