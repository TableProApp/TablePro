import AppKit
import Combine
import Observation
import os
import OSLog
import TableProConnectionLibrary

// Only the window knows which of its connections is on screen, so the rail asks rather than capturing one.
@MainActor
internal protocol WorkspaceRailHost: AnyObject {
    var hostedConnectionIds: [UUID] { get }
    var selectedConnectionId: UUID? { get }
    func selectHostedConnection(_ connectionId: UUID)
}

// AppKit outline on purpose: middle-click, drops that land only between connections or among one connection's entries,
// and a drag out of the window, none of which a SwiftUI list routes.
@MainActor
internal final class WorkspaceRailOutlineView: NSOutlineView, ContextMenuRowIdentifying {
    internal var onMiddleClick: ((Int) -> Void)?
    internal var rowIdentity: ((Int) -> AnyHashable?)?
    internal var onDragMoved: ((NSDraggingSession, NSPoint) -> Void)?

    // Set the moment the strip hides: AppKit hides a collapsing item only after its animation, so the list could take first key view.
    internal var isStripShown = true

    override internal var canBecomeKeyView: Bool {
        isStripShown && super.canBecomeKeyView
    }

    override internal init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("workspace"))
        column.resizingMask = .autoresizingMask
        addTableColumn(column)
        outlineTableColumn = column
        headerView = nil
        style = .sourceList
        rowSizeStyle = .custom
        backgroundColor = .clear
        allowsMultipleSelection = false
        allowsEmptySelection = true
        floatsGroupRows = false
        autosaveExpandedItems = false
        // Rows stay expanded with no disclosure triangle, whose column a level-0 row would otherwise keep empty.
        // Entry rows indent inside their own cell instead.
        indentationPerLevel = 0
        // A source list draws the selection over the spacing, so a tile's own padding separates entries.
        intercellSpacing = NSSize(width: 0, height: 0)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("WorkspaceRailOutlineView does not support NSCoder init")
    }

    override internal func frameOfOutlineCell(atRow row: Int) -> NSRect {
        .zero
    }

    // Read from the rows: the source list pads the first one down from the document's top, and rows differ in height.
    internal func scrollGeometry(viewportHeight: CGFloat) -> WorkspaceRailScrollGeometry {
        WorkspaceRailScrollGeometry(
            rowFrames: (0 ..< numberOfRows).map { rect(ofRow: $0) }.map { ($0.minY, $0.maxY) },
            viewportHeight: viewportHeight
        )
    }

    override internal func keyDown(with event: NSEvent) {
        guard !interpretCommandKey(event), !interpretPageKey(event) else { return }
        super.keyDown(with: event)
    }

    // NSResponder implements neither, so neither calls super.
    override internal func scrollPageUp(_ sender: Any?) {
        enclosingScrollView?.pageUp(sender)
    }

    override internal func scrollPageDown(_ sender: Any?) {
        enclosingScrollView?.pageDown(sender)
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        showContextMenuForSelectedRow() || super.accessibilityPerformShowMenu()
    }

    internal func contextMenuRowIdentity(_ row: Int) -> AnyHashable? {
        rowIdentity?(row)
    }

    override internal func otherMouseUp(with event: NSEvent) {
        guard event.isMiddleButton else {
            super.otherMouseUp(with: event)
            return
        }
        let point = convert(event.locationInWindow, from: nil)
        let clicked = row(at: point)
        guard clicked >= 0 else { return }
        onMiddleClick?(clicked)
    }

    override internal func draggingSession(_ session: NSDraggingSession, movedTo screenPoint: NSPoint) {
        super.draggingSession(session, movedTo: screenPoint)
        onDragMoved?(session, screenPoint)
    }
}

// Reference type because `NSOutlineView` tracks rows by object identity.
@MainActor
internal final class WorkspaceRailItem: NSObject {
    internal let row: WorkspaceRailRow
    internal var entries: [WorkspaceRailEntry]
    internal var children: [WorkspaceRailItem] = []
    internal var opensGroup = true
    internal var closesGroup = true

    internal init(row: WorkspaceRailRow, entries: [WorkspaceRailEntry]) {
        self.row = row
        self.entries = entries
    }

    internal var lead: WorkspaceRailEntry? { entries.first }

    // What one keystroke can match on this row: the name and second line it draws.
    internal func typeSelectStrings(in presentation: WorkspaceRailPresentation) -> [String] {
        guard let lead else { return [] }
        switch (row, presentation) {
        case (.connection, _):
            return entries.count == 1 ? [lead.connection.name, lead.container] : [lead.connection.name]
        case (.entry, .list):
            return [lead.container]
        case (.entry, .tiles):
            return [lead.connection.name, lead.container]
        }
    }
}

internal struct WorkspaceRailServerTool: Equatable {
    internal let title: String
    internal let command: Selector
    internal let railAction: Selector
    // The workspace the item names when it is not the row's entry, such as a connection row over several entries.
    internal var workspace: WorkspaceID?
}

@MainActor
internal final class WorkspaceRailViewController: NSViewController {
    private var rowSizeObservation: AnyCancellable?
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "WorkspaceRail")
    private static let reorderType = NSPasteboard.PasteboardType("com.TablePro.workspaceRailEntry")

    internal var onLayoutChange: ((WorkspaceRailMetrics.Layout) -> Void)?
    internal var onEntryCountChange: ((Int) -> Void)?
    internal var onWidthChange: (() -> Void)?
    internal weak var host: (any WorkspaceRailHost)?

    private let scrollView = NSScrollView()
    private let outlineView = WorkspaceRailOutlineView()
    private let addButton = WorkspaceRailAddButton()
    private var addButtonLeading: NSLayoutConstraint?
    private var addButtonCentered: NSLayoutConstraint?

    // Resolves the sidebar icon size; anything but `.custom` on the rail itself would size every row alike.
    private let rowSizeProbe = NSTableView()

    private var entries: [WorkspaceRailEntry] = []
    private var rootItems: [WorkspaceRailItem] = []
    private var itemsByRow: [WorkspaceRailRow: WorkspaceRailItem] = [:]
    private var layout: WorkspaceRailMetrics.Layout = WorkspaceRailMetrics.medium
    internal private(set) var presentation: WorkspaceRailPresentation = .list
    private var rowHeights = WorkspaceRailRowHeights(layout: WorkspaceRailMetrics.medium, rowSizeStyle: .medium)
    private var reportedWidth: CGFloat = 0
    private var changeCancellable: AnyCancellable?
    private var statusCancellable: AnyCancellable?
    private let activationObserver = OSAllocatedUnfairLock<(any NSObjectProtocol)?>(uncheckedState: nil)
    private let scrollObserver = OSAllocatedUnfairLock<(any NSObjectProtocol)?>(uncheckedState: nil)
    private var contentTopConstraint: NSLayoutConstraint?

    // Settled once the scroll stops changing: a legacy mouse never posts the live-scroll pair.
    private var scrollSettle: DispatchWorkItem?

    // A reorder autoscrolls the strip, so settling during one would fight the drag.
    private var isReordering = false
    private var draggedPayload: WorkspaceRailDragPayload?

    // A drag session reports Escape and a release outside every window the same way, so the key is latched as it
    // arrives, as the editor tab strip does.
    private var dragWasCancelled = false
    private var dragCancelMonitor: Any?
    internal var reducesMotion: () -> Bool = { MotionAccessibility.systemReduceMotion }
    internal var isPrimaryButtonDown: () -> Bool = { NSEvent.pressedMouseButtons & 1 != 0 }

    private var needsSelectionReveal = false

    // A reload rebuilds every outline item, so the outline drops its selection and putting it back posts a change.
    // That restore must not scroll a strip the user moved away from the active entry.
    private var isRestoringSelection = false

    // A commit for the workspace already applied has nothing to do, which is what the arrow keys hit constantly.
    private var appliedSelection: WorkspaceID?

    private let loadEntries: @MainActor () -> [WorkspaceRailEntry]

    internal init(entries: @escaping @MainActor () -> [WorkspaceRailEntry] = { WorkspaceRailStore.entries }) {
        loadEntries = entries
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("WorkspaceRailViewController does not support NSCoder init")
    }

    internal var currentLayout: WorkspaceRailMetrics.Layout {
        layout
    }

    internal var isStripShown: Bool {
        get { outlineView.isStripShown }
        set { outlineView.isStripShown = newValue }
    }

    // The list the keyboard lands in for Focus Connections.
    internal var keyboardTarget: NSView {
        outlineView
    }

    override func loadView() {
        // The grouped list's width, which the split view keeps until the user drags or an autosave restores another.
        view = NSView(frame: NSRect(x: 0, y: 0, width: WorkspaceRailMetrics.defaultWidth, height: 400))

        rowSizeProbe.rowSizeStyle = .default
        outlineView.dataSource = self
        outlineView.delegate = self
        outlineView.target = self
        outlineView.action = #selector(handleRowClick)
        outlineView.menu = contextMenu()
        outlineView.registerForDraggedTypes([Self.reorderType])
        outlineView.setDraggingSourceOperationMask(.move, forLocal: true)
        outlineView.setDraggingSourceOperationMask([], forLocal: false)
        outlineView.onMiddleClick = { [weak self] row in self?.closeWorkspace(atRow: row) }
        outlineView.onDragMoved = { [weak self] session, point in self?.dragMoved(session, to: point) }
        outlineView.rowIdentity = { [weak self] row in
            (self?.outlineView.item(atRow: row) as? WorkspaceRailItem)?.row
        }
        outlineView.setAccessibilityIdentifier("workspace-rail")
        outlineView.setAccessibilityLabel(String(localized: "Open Connections"))

        scrollView.documentView = outlineView
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.hasHorizontalScroller = false
        scrollView.drawsBackground = false
        // Writing `contentInsets` clears the automatic flag anyway, and the safe area here is already zero.
        scrollView.automaticallyAdjustsContentInsets = false
        scrollView.contentView.postsBoundsChangedNotifications = true
        scrollView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scrollView)
        view.addSubview(addButton)

        let leading = addButton.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 12)
        let centered = addButton.centerXAnchor.constraint(equalTo: view.centerXAnchor)
        addButtonLeading = leading
        addButtonCentered = centered
        NSLayoutConstraint.activate([
            scrollView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scrollView.bottomAnchor.constraint(equalTo: addButton.topAnchor, constant: -6),
            addButton.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -8),
        ])
        applyAddButtonPlacement()
        pinContentBelowTitleBar()
    }

    // The safe-area inset clears the window buttons; the content layout guide did not.
    private func pinContentBelowTitleBar() {
        contentTopConstraint?.isActive = false
        let constraint = scrollView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor)
        constraint.isActive = true
        contentTopConstraint = constraint
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        statusCancellable = WorkspaceRailStore.statusChanges
            .receive(on: RunLoop.main)
            .sink { [weak self] connectionId in
                self?.refreshStatus(of: connectionId)
            }
        changeCancellable = WorkspaceRailStore.changes
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.reload()
            }
        // An Appearance change happens outside the app, so the system row size is re-read on return.
        let observer = NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshLayoutIfNeeded() }
        }
        activationObserver.withLockUnchecked { $0 = observer }
        observeScrollPosition()
        observeRowSizePreference()
        reload()
    }

    private func observeScrollPosition() {
        let observer = NotificationCenter.default.addObserver(
            forName: NSView.boundsDidChangeNotification,
            object: scrollView.contentView,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.scheduleScrollSettle() }
        }
        scrollObserver.withLockUnchecked { $0 = observer }
    }

    // Re-armed on every bounds change, so the strip settles once scrolling stops, not once per frame.
    private func scheduleScrollSettle() {
        scrollSettle?.cancel()
        guard presentation == .tiles else { return }
        let work = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated { self?.settleScrollPosition() }
        }
        scrollSettle = work
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.scrollSettleDelay, execute: work)
    }

    private static let scrollSettleDelay: TimeInterval = 0.12

    // Tiles only: a viewport edge through a tile deletes its glyph and leaves the label behind (#2452). A list row
    // cut at the edge reads as a scrolled line of text, as in any sidebar.
    private func settleScrollPosition() {
        guard !isReordering, presentation == .tiles else { return }
        let clipView = scrollView.contentView
        let selected = outlineView.selectedRow
        let settled = scrollGeometry.settledOrigin(
            proposed: clipView.bounds.origin.y,
            selectedRow: selected >= 0 ? selected : nil
        )
        guard abs(settled - clipView.bounds.origin.y) > 0.5 else { return }
        let origin = NSPoint(x: clipView.bounds.origin.x, y: settled)
        guard !reducesMotion() else {
            clipView.setBoundsOrigin(origin)
            scrollView.reflectScrolledClipView(clipView)
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.15
            clipView.animator().setBoundsOrigin(origin)
        } completionHandler: { [weak self] in
            guard let self else { return }
            self.scrollView.reflectScrolledClipView(clipView)
        }
    }

    // Recomputed: the rows, their heights and the viewport all move.
    private var scrollGeometry: WorkspaceRailScrollGeometry {
        outlineView.scrollGeometry(viewportHeight: scrollView.contentView.bounds.height)
    }

    private func applyBottomInset() {
        let inset = presentation == .tiles ? scrollGeometry.bottomInset(documentHeight: outlineView.frame.height) : 0
        guard abs(scrollView.contentInsets.bottom - inset) > 0.5 else { return }
        scrollView.contentInsets = NSEdgeInsets(top: 0, left: 0, bottom: inset, right: 0)
    }

    // Held until the clip view has a height: no bounds notification follows a frame resize, and `NSTableView` never reveals a selection it already holds.
    private func requestSelectionReveal() {
        needsSelectionReveal = true
        revealSelectedRowIfNeeded()
    }

    private func revealSelectedRowIfNeeded() {
        guard needsSelectionReveal, scrollView.contentView.bounds.height > 0 else { return }
        needsSelectionReveal = false
        revealSelectedRow()
    }

    // Silent while the entry is whole on screen: every rail reloads on any window's change.
    private func revealSelectedRow() {
        let clipView = scrollView.contentView
        guard let origin = scrollGeometry.revealOrigin(
            row: outlineView.selectedRow,
            currentOrigin: clipView.bounds.origin.y
        ) else { return }
        clipView.scroll(to: NSPoint(x: clipView.bounds.origin.x, y: origin))
        scrollView.reflectScrolledClipView(clipView)
    }

    override func viewWillAppear() {
        super.viewWillAppear()
        pinContentBelowTitleBar()
        refreshLayoutIfNeeded()
    }

    deinit {
        if let observer = activationObserver.withLockUnchecked({ $0 }) {
            NotificationCenter.default.removeObserver(observer)
        }
        if let observer = scrollObserver.withLockUnchecked({ $0 }) {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    // Not the split view's resize callback, which runs before the strip has its new width.
    override func viewDidLayout() {
        super.viewDidLayout()
        outlineView.sizeLastColumnToFit()
        applyPresentation()
        applyBottomInset()
        revealSelectedRowIfNeeded()
        guard view.frame.width != reportedWidth else { return }
        reportedWidth = view.frame.width
        onWidthChange?()
    }

    // The width alone picks list or tiles, so dragging the divider is the whole control.
    private func applyPresentation() {
        let next = layout.presentation(forWidth: view.frame.width)
        guard next != presentation else { return }
        presentation = next
        applyAddButtonPlacement()
        rebuildRows()
        requestSelectionReveal()
    }

    // Leading under a list, as a sidebar's bottom bar sits; centred under a column of tiles.
    private func applyAddButtonPlacement() {
        addButtonLeading?.isActive = presentation == .list
        addButtonCentered?.isActive = presentation == .tiles
    }

    private func reload() {
        entries = loadEntries()
        Self.logger.debug(
            """
            reload rail=\(self.railName, privacy: .public) \
            entries=\(self.entries.count, privacy: .public) \
            [\(self.entries.map(\.workspace).map(Self.describe).joined(separator: " "), privacy: .private(mask: .hash))]
            """
        )
        rebuildRows()
        onEntryCountChange?(entries.count)
    }

    private func rebuildRows() {
        let byWorkspace = Dictionary(entries.map { ($0.workspace, $0) }, uniquingKeysWith: { first, _ in first })
        func rowEntries(for row: WorkspaceRailRow) -> [WorkspaceRailEntry] {
            switch row {
            case .connection(let connectionId):
                return self.entries.filter { $0.workspace.connectionId == connectionId }
            case .entry(let workspace):
                return byWorkspace[workspace].map { [$0] } ?? []
            }
        }
        var lookup: [WorkspaceRailRow: WorkspaceRailItem] = [:]
        rootItems = WorkspaceRailGrouping.nodes(self.entries.map(\.id), presentation: presentation).map { node in
            let item = WorkspaceRailItem(row: node.row, entries: rowEntries(for: node.row))
            item.opensGroup = node.opensGroup
            item.closesGroup = node.closesGroup
            item.children = node.children.map { WorkspaceRailItem(row: $0, entries: rowEntries(for: $0)) }
            lookup[node.row] = item
            for child in item.children {
                lookup[child.row] = child
            }
            return item
        }
        itemsByRow = lookup
        outlineView.reloadData()
        outlineView.expandItem(nil, expandChildren: true)
        applyBottomInset()
        applySelection()
    }

    // A phase moves one connection's status and never which rows are listed, so only its rows repaint.
    private func refreshStatus(of connectionId: UUID) {
        guard entries.contains(where: { $0.workspace.connectionId == connectionId }) else { return }
        let latest = loadEntries()
        guard latest.map(\.id) == entries.map(\.id) else {
            reload()
            return
        }
        entries = latest
        let byWorkspace = Dictionary(latest.map { ($0.workspace, $0) }, uniquingKeysWith: { first, _ in first })
        var rows = IndexSet()
        for item in itemsByRow.values where item.lead?.workspace.connectionId == connectionId {
            item.entries = item.entries.compactMap { byWorkspace[$0.workspace] }
            let row = outlineView.row(forItem: item)
            if row >= 0 { rows.insert(row) }
        }
        guard !rows.isEmpty else { return }
        outlineView.reloadData(forRowIndexes: rows, columnIndexes: IndexSet(integer: 0))
    }

    private static func describe(_ workspace: WorkspaceID) -> String {
        "\(workspace.connectionId.uuidString.prefix(8)):\(workspace.container.isEmpty ? "-" : workspace.container)"
    }

    // Every rail lists every workspace, so a log line names which window's rail wrote it.
    private var railName: String {
        guard let connectionId = host?.selectedConnectionId else { return "none" }
        return String(connectionId.uuidString.prefix(8))
    }

    private func observeRowSizePreference() {
        var lastRowSize = AppSettingsManager.shared.general.sidebarRowSize
        rowSizeObservation = AppSettingsManager.shared.generalSlice.onMainActorChange { [weak self] in
            let current = AppSettingsManager.shared.general.sidebarRowSize
            guard current != lastRowSize else { return }
            lastRowSize = current
            self?.refreshLayoutIfNeeded()
        }
    }

    // Same size as the object list beside it, including a size the user set.
    private var resolvedRowSizeStyle: NSTableView.RowSizeStyle {
        let preference = AppSettingsManager.shared.general.sidebarRowSize
        guard preference == .matchSystem else {
            return SidebarRowSizeResolver.rowSizeStyle(for: preference)
        }
        return rowSizeProbe.effectiveRowSizeStyle
    }

    internal func refreshLayoutIfNeeded() {
        let style = resolvedRowSizeStyle
        let resolved = WorkspaceRailMetrics.layout(for: style)
        guard resolved != layout else { return }
        layout = resolved
        rowHeights = WorkspaceRailRowHeights(layout: resolved, rowSizeStyle: style)
        outlineView.sizeLastColumnToFit()
        presentation = resolved.presentation(forWidth: view.frame.width)
        applyAddButtonPlacement()
        rebuildRows()
        // A scroll offset that moves nothing posts no bounds change, so neither the settle nor the reveal would run on its own.
        requestSelectionReveal()
        scheduleScrollSettle()
        onLayoutChange?(resolved)
    }

    // The entry this window shows, not the connection's browse cursor, which a torn-off window shares.
    private var activeWorkspace: WorkspaceID? {
        guard let connectionId = host?.selectedConnectionId else { return nil }
        if let shown = WindowManager.shared.coordinator(for: connectionId, in: view.window)?
            .tabManager.visibleContainer {
            return WorkspaceID(connectionId: connectionId, container: shown)
        }
        return WorkspaceRailStore.browsedWorkspace(for: connectionId)
    }

    // The entry list is unchanged by a connection switch, so only the highlight moves.
    internal func refreshSelection() {
        applySelection()
    }

    private func applySelection() {
        let browsed = activeWorkspace
        let ids = entries.map(\.id)
        guard let index = WorkspaceRailStore.selectedRow(
            connectionId: host?.selectedConnectionId,
            browsed: browsed,
            in: ids
        ) else {
            Self.logger.debug(
                """
                applySelection rail=\(self.railName, privacy: .public) \
                browsed=\(browsed.map(Self.describe) ?? "none", privacy: .private(mask: .hash)) row=none
                """
            )
            appliedSelection = nil
            outlineView.deselectAll(nil)
            return
        }
        let previousSelection = appliedSelection
        let workspace = ids[index]
        appliedSelection = workspace
        let rowKey = WorkspaceRailGrouping.row(showing: workspace, presentation: presentation, in: ids)
        let row = itemsByRow[rowKey].map { outlineView.row(forItem: $0) } ?? -1
        Self.logger.debug(
            """
            applySelection rail=\(self.railName, privacy: .public) \
            browsed=\(browsed.map(Self.describe) ?? "none", privacy: .private(mask: .hash)) \
            row=\(row, privacy: .public) applied=\(Self.describe(workspace), privacy: .private(mask: .hash))
            """
        )
        guard row >= 0 else {
            outlineView.deselectAll(nil)
            return
        }
        isRestoringSelection = true
        outlineView.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        isRestoringSelection = false
        guard previousSelection != appliedSelection else { return }
        requestSelectionReveal()
    }

    @objc
    private func handleRowClick() {
        commit(row: outlineView.clickedRow)
    }

    override func insertNewline(_ sender: Any?) {
        commit(row: outlineView.selectedRow)
    }

    // Found before the window's `performClose:` whenever the strip is focused; closes the connection when the entry is its only one.
    @objc
    internal func performClose(_ sender: Any?) {
        guard let workspace = appliedSelection else {
            // Swallowing Close here would leave the command dead in a window that has tabs.
            view.window?.performClose(sender)
            return
        }
        close(workspace)
    }

    private func item(atRow row: Int) -> WorkspaceRailItem? {
        guard row >= 0 else { return nil }
        return outlineView.item(atRow: row) as? WorkspaceRailItem
    }

    // A connection row opens the entry its connection was last browsing.
    private func commit(row: Int) {
        guard let item = item(atRow: row),
              let workspace = WorkspaceRailGrouping.workspace(
                  openedBy: item.row,
                  browsed: item.lead.flatMap { WorkspaceRailStore.browsedWorkspace(for: $0.workspace.connectionId) },
                  in: entries.map(\.id)
              )
        else { return }
        commit(workspace)
    }

    private func commit(_ workspace: WorkspaceID) {
        // Clicking the highlighted entry again retries a switch whose object browser stayed behind.
        guard workspace != appliedSelection
            || WorkspaceRailStore.browsedWorkspace(for: workspace.connectionId) != workspace
        else {
            Self.logger.debug(
                "commit rail=\(self.railName, privacy: .public) ignored: already at \(Self.describe(workspace), privacy: .private(mask: .hash))"
            )
            applySelection()
            return
        }
        Self.logger.info(
            """
            commit rail=\(self.railName, privacy: .public) \
            was=\(self.appliedSelection.map(Self.describe) ?? "none", privacy: .private(mask: .hash)) \
            now=\(Self.describe(workspace), privacy: .private(mask: .hash))
            """
        )
        appliedSelection = workspace
        activate(workspace)
    }

    // `applySelection` reads the window back, so a row another window hosts leaves this rail's highlight where it was.
    private func activate(_ workspace: WorkspaceID) {
        guard let shown = show(workspace) else { return }
        moveBrowseCursor(of: shown.window, to: workspace)
        applySelection()
    }

    // Raised directly: `TabRouter.openConnection` resolves through `ConnectionStorage` and fails for an unsaved URL connection.
    private func show(_ workspace: WorkspaceID) -> (window: NSWindow, host: MainSplitViewController)? {
        guard let window = WindowManager.shared.window(for: workspace.connectionId),
              let host = window.contentViewController as? MainSplitViewController else {
            Self.logger.error(
                "show has no window target=\(Self.describe(workspace), privacy: .private(mask: .hash))"
            )
            return nil
        }

        // Before the raise, or the window comes forward still showing the connection it had.
        host.selectHostedConnection(workspace.connectionId)

        guard window !== view.window else { return (window, host) }

        Self.logger.info(
            """
            show rail=\(self.railName, privacy: .public) \
            target=\(Self.describe(workspace), privacy: .private(mask: .hash)) \
            window=\(window.windowNumber, privacy: .public) visible=\(window.isVisible, privacy: .public)
            """
        )
        window.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate()
        return (window, host)
    }

    // `BrowseCursorCoordinator.goToEntry` brings the tabs forward and moves the tree, in that order.
    private func moveBrowseCursor(of window: NSWindow, to workspace: WorkspaceID) {
        guard !workspace.container.isEmpty else {
            Self.logger.debug("moveBrowseCursor skipped: unnamed container")
            return
        }
        // By connection, never by window alone, which answers with the window's selected workspace.
        guard let coordinator = WindowManager.shared.coordinator(for: workspace.connectionId, in: window) else {
            Self.logger.error(
                """
                moveBrowseCursor has no coordinator target=\(Self.describe(workspace), privacy: .private(mask: .hash)) \
                window=\(window.windowNumber, privacy: .public)
                """
            )
            return
        }
        Self.logger.info("moveBrowseCursor to=\(Self.describe(workspace), privacy: .private(mask: .hash))")
        coordinator.browseCursorCoordinator.goToEntry(workspace.container)
    }

    // A commit, not a highlight: the command names where it goes.
    internal func activateWorkspace(offsetBy offset: Int) {
        guard let next = WorkspaceRailOrdering.cycled(
            in: entries.map(\.id),
            from: appliedSelection,
            by: offset
        ) else { return }
        commit(next)
        requestSelectionReveal()
    }

    private func contextMenu() -> NSMenu {
        let menu = NSMenu()
        menu.delegate = self
        return menu
    }

    @objc
    private func openInNewWindow(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID else { return }
        WindowManager.shared.moveToNewWindow(connectionId: workspace.connectionId)
    }

    // Not `showServerDashboard(_:)`: the rail sits ahead of the window in the responder chain and would take the menu bar's command.
    @objc
    private func showWorkspaceServerDashboard(_ sender: NSMenuItem) {
        runServerTool(#selector(MainSplitViewController.showServerDashboard(_:)), from: sender)
    }

    @objc
    private func showWorkspaceQueryInsights(_ sender: NSMenuItem) {
        runServerTool(#selector(MainSplitViewController.showQueryInsights(_:)), from: sender)
    }

    // Both tools are server-wide, so the browse cursor stays: going to the row's container would switch databases for nothing.
    private func runServerTool(_ command: Selector, from sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID,
              let shown = show(workspace) else { return }
        applySelection()
        guard MainSplitViewController.isEnabled(command, context: shown.host.menuValidationContext) else { return }
        NSApp.sendAction(command, to: shown.host, from: sender)
    }

    // The Database menu's titles, order and commands, offered on the menu bar's own answer.
    internal static func serverTools(offeredWith context: MenuValidationContext) -> [WorkspaceRailServerTool] {
        [
            WorkspaceRailServerTool(
                title: String(localized: "Server Dashboard"),
                command: #selector(MainSplitViewController.showServerDashboard(_:)),
                railAction: #selector(showWorkspaceServerDashboard(_:))
            ),
            WorkspaceRailServerTool(
                title: String(localized: "Query Insights"),
                command: #selector(MainSplitViewController.showQueryInsights(_:)),
                railAction: #selector(showWorkspaceQueryInsights(_:))
            ),
        ].filter { MainSplitViewController.isEnabled($0.command, context: context) }
    }

    // The terminal module's tool, titled for the client the row's own target takes.
    internal static func terminalTool(
        offering client: TerminalCLIRegistry.Client?,
        for workspace: WorkspaceID
    ) -> WorkspaceRailServerTool? {
        guard let client else { return nil }
        return WorkspaceRailServerTool(
            title: TerminalCLIRegistry.openTitle(for: client),
            command: #selector(MainSplitViewController.openTerminalClient(_:)),
            railAction: #selector(openWorkspaceTerminalClient(_:)),
            workspace: workspace
        )
    }

    internal static func sshShellTool(for workspace: WorkspaceID) -> WorkspaceRailServerTool {
        WorkspaceRailServerTool(
            title: TerminalSSHShellLauncher.title,
            command: #selector(MainSplitViewController.openSSHShell(_:)),
            railAction: #selector(openWorkspaceSSHShell(_:)),
            workspace: workspace
        )
    }

    private static func serverTools(for workspace: WorkspaceID) -> [WorkspaceRailServerTool] {
        let host = WindowManager.shared.window(for: workspace.connectionId)?.contentViewController as? MainSplitViewController
        guard let host, let context = host.menuValidationContext(forHosted: workspace.connectionId) else { return [] }
        var tools = serverTools(offeredWith: context)
        if let terminal = terminalTool(offering: host.terminalClientOffer(forHosted: workspace), for: workspace) {
            tools.append(terminal)
        }
        if host.offersSSHShell(forHosted: workspace) {
            tools.append(sshShellTool(for: workspace))
        }
        return tools
    }

    // The row's own connection and database, whichever the window shows. The browse cursor stays: a terminal tab shows
    // in every entry, and the client is given the row's database.
    @objc
    private func openWorkspaceTerminalClient(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID, let shown = show(workspace) else { return }
        applySelection()
        shown.host.openTerminalClient(forHosted: workspace)
    }

    @objc
    private func openWorkspaceSSHShell(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID, let shown = show(workspace) else { return }
        applySelection()
        shown.host.openSSHShell(forHosted: workspace)
    }

    @objc
    private func closeWorkspace(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID else { return }
        close(workspace)
    }

    // Not `closeConnection(_:)`: that is the File menu's nil-target action, and the rail sits ahead of its owner in the responder chain.
    @objc
    private func closeWorkspaceConnection(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID else { return }
        close(connectionId: workspace.connectionId)
    }

    // A connection row with entries under it names no one entry, so a middle-click there closes nothing.
    private func closeWorkspace(atRow row: Int) {
        guard let item = item(atRow: row), item.entries.count == 1, let entry = item.lead else { return }
        close(entry.workspace)
    }

    private func close(_ workspace: WorkspaceID) {
        Task { await WorkspaceCloseAction.close(workspace) }
    }

    // Named after the container: "Close %@" reads as closing the connection in some languages.
    internal static func containerCloseTitle(for entry: WorkspaceRailEntry) -> String {
        let format = entry.containerTarget == .schema
            ? String(localized: "Close Schema “%@”")
            : String(localized: "Close Database “%@”")
        return String(format: format, entry.container)
    }

    private func closeScope(for workspace: WorkspaceID) -> WorkspaceCloseAction.Scope {
        guard !workspace.container.isEmpty else { return .connection }
        let count = entries.count { $0.workspace.connectionId == workspace.connectionId }
        return WorkspaceCloseAction.scope(entryCount: count)
    }

    private func close(connectionId: UUID) {
        Task { await ConnectionCloseAction.close(connectionId: connectionId) }
    }

    // Releases the database file and keeps the session, so tabs, schema cache and position stay; the next query takes it again.
    @objc
    private func releaseWorkspaceFileLock(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID,
              let entry = entries.first(where: { $0.workspace.connectionId == workspace.connectionId })
        else { return }
        let presentingWindow = view.window
        Task {
            await ConnectionFileLockAction.release(
                connectionId: workspace.connectionId,
                connectionName: entry.connection.name,
                presentingWindow: presentingWindow
            )
        }
    }

    // Run by the hosting window so its pane shows the attempt and any failure; re-read, as the menu may have stayed open.
    @objc
    private func performWorkspaceConnectionAction(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID,
              let action = ConnectionMenuPolicy.primaryAction(
                  status: ConnectionStatusResolver.status(for: workspace.connectionId)
              ),
              let shown = show(workspace)
        else { return }
        applySelection()
        shown.host.performConnectionAction(action, for: workspace.connectionId)
    }

    // Every workspace of the connection shares the session, so its other rows go quiet too; no window closes.
    @objc
    private func disconnectWorkspace(_ sender: NSMenuItem) {
        guard let workspace = sender.representedObject as? WorkspaceID,
              let entry = entries.first(where: { $0.workspace.connectionId == workspace.connectionId })
        else { return }
        // This window, not the connection's most recent one, which can be behind it or miniaturized.
        let presentingWindow = view.window
        Task {
            await ConnectionDisconnectAction.disconnect(
                connectionId: workspace.connectionId,
                connectionName: entry.connection.name,
                presentingWindow: presentingWindow
            )
        }
    }

    // Outside every window the drop has nowhere to land, so the image does not slide back: the connection opens there.
    private func dragMoved(_ session: NSDraggingSession, to screenPoint: NSPoint) {
        session.animatesToStartingPositionsOnCancelOrFail = !opensNewWindow(at: screenPoint)
    }

    private func opensNewWindow(at screenPoint: NSPoint) -> Bool {
        guard let payload = draggedPayload,
              WindowManager.shared.canMoveToNewWindow(connectionId: payload.workspace.connectionId)
        else { return false }
        return !NSApp.windows.contains { $0.isVisible && $0.frame.contains(screenPoint) }
    }
}

// A connection row carries its connection; an entry row or a tile carries its entry.
internal struct WorkspaceRailDragPayload: Codable, Equatable {
    internal let workspace: WorkspaceID
    internal let movesConnection: Bool
}

// Measured once per sidebar icon size: an entry row is the system's own source-list row, a connection row with a second
// line adds that line, and tiles are measured by their cell.
@MainActor
internal struct WorkspaceRailRowHeights {
    internal let entry: CGFloat
    internal let connectionWithDetail: CGFloat
    private let tiles: [Bool: [Bool: CGFloat]]

    internal init(layout: WorkspaceRailMetrics.Layout, rowSizeStyle: NSTableView.RowSizeStyle) {
        let probe = NSTableView()
        probe.style = .sourceList
        probe.rowSizeStyle = rowSizeStyle == .default ? .medium : rowSizeStyle
        let system = max(probe.rowHeight, layout.iconSize + 4)
        let lines = NSLayoutManager()
        let twoLines = lines.defaultLineHeight(for: layout.nameFont) + lines.defaultLineHeight(for: layout.detailFont)
        entry = system
        connectionWithDetail = max(system, ceil(twoLines + 8))
        var tiles: [Bool: [Bool: CGFloat]] = [:]
        for opens in [true, false] {
            for closes in [true, false] {
                tiles[opens, default: [:]][closes] = WorkspaceRailCellView.rowHeight(
                    for: layout, opensGroup: opens, closesGroup: closes
                )
            }
        }
        self.tiles = tiles
    }

    internal func tile(opensGroup: Bool, closesGroup: Bool) -> CGFloat {
        tiles[opensGroup]?[closesGroup] ?? entry
    }
}

extension WorkspaceRailViewController: CloseCommandNaming {
    // Matches the strip's own menu word for word; nil while nothing is highlighted, so the window's title applies.
    internal var closeCommandTitle: String? {
        guard let workspace = appliedSelection,
              let entry = entries.first(where: { $0.workspace == workspace })
        else { return nil }
        guard closeScope(for: workspace) == .container else {
            return String(format: String(localized: "Close Connection “%@”"), entry.connection.name)
        }
        return Self.containerCloseTitle(for: entry)
    }
}

extension WorkspaceRailViewController: NSMenuDelegate {
    internal func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        guard let item = item(atRow: outlineView.clickedRow), let entry = item.lead else { return }
        // A connection row over several entries names none of them, so it offers no Close Database, and its client opens
        // on the database the connection browses.
        let namesOneEntry = item.entries.count == 1
        let named = namesOneEntry
            ? entry.workspace
            : WorkspaceID(connectionId: entry.workspace.connectionId, container: "")
        populate(
            menu,
            for: entry,
            serverTools: Self.serverTools(for: named),
            offersContainerClose: namesOneEntry
        )
    }

    // Lighter actions first and the one that ends the connection last, the order Finder and Mail keep.
    internal func populate(
        _ menu: NSMenu,
        for entry: WorkspaceRailEntry,
        serverTools: [WorkspaceRailServerTool],
        offersContainerClose: Bool = true
    ) {
        if let title = entry.presentation.primaryActionTitle {
            addItem(
                to: menu,
                title: title,
                action: #selector(performWorkspaceConnectionAction(_:)),
                workspace: entry.workspace
            )
            menu.addItem(.separator())
        }

        if WindowManager.shared.canMoveToNewWindow(connectionId: entry.workspace.connectionId) {
            addItem(
                to: menu,
                title: String(localized: "Open in New Window"),
                action: #selector(openInNewWindow(_:)),
                workspace: entry.workspace
            )
            menu.addItem(.separator())
        }

        // No key equivalent: a context item's chord would run on the window's connection, not the row's.
        for tool in serverTools {
            addItem(to: menu, title: tool.title, action: tool.railAction, workspace: tool.workspace ?? entry.workspace)
        }
        if !serverTools.isEmpty {
            menu.addItem(.separator())
        }

        if let releaseTitle = ConnectionFileLockAction.commandTitle(
            connectionId: entry.workspace.connectionId
        ) {
            addItem(
                to: menu,
                title: releaseTitle,
                action: #selector(releaseWorkspaceFileLock(_:)),
                workspace: entry.workspace
            )
        }

        if ConnectionMenuPolicy.showsDisconnect(status: entry.status, holdsSession: entry.holdsSession) {
            addItem(
                to: menu,
                title: String(localized: "Disconnect"),
                action: #selector(disconnectWorkspace(_:)),
                workspace: entry.workspace
            )
            menu.addItem(.separator())
        }

        if offersContainerClose, closeScope(for: entry.workspace) == .container {
            addItem(
                to: menu,
                title: Self.containerCloseTitle(for: entry),
                action: #selector(closeWorkspace(_:)),
                workspace: entry.workspace
            )
        }

        addItem(
            to: menu,
            title: String(format: String(localized: "Close Connection “%@”"), entry.connection.name),
            action: #selector(closeWorkspaceConnection(_:)),
            workspace: entry.workspace
        )
    }

    private func addItem(to menu: NSMenu, title: String, action: Selector, workspace: WorkspaceID) {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
        item.target = self
        item.representedObject = workspace
        menu.addItem(item)
    }
}

extension WorkspaceRailViewController: NSOutlineViewDataSource {
    internal func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        guard let item = item as? WorkspaceRailItem else { return rootItems.count }
        return item.children.count
    }

    internal func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        guard let item = item as? WorkspaceRailItem else { return rootItems[index] }
        return item.children[index]
    }

    internal func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        !((item as? WorkspaceRailItem)?.children.isEmpty ?? true)
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        draggingSession session: NSDraggingSession,
        willBeginAt screenPoint: NSPoint,
        forItems draggedItems: [Any]
    ) {
        isReordering = true
        beginWatchingForDragCancel()
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        draggingSession session: NSDraggingSession,
        endedAt screenPoint: NSPoint,
        operation: NSDragOperation
    ) {
        let wasCancelled = takeDragCancel()
        defer {
            isReordering = false
            draggedPayload = nil
            scheduleScrollSettle()
        }
        guard operation.isEmpty, !wasCancelled, let payload = draggedPayload, opensNewWindow(at: screenPoint) else {
            return
        }
        WindowManager.shared.moveToNewWindow(connectionId: payload.workspace.connectionId)
    }

    internal func beginWatchingForDragCancel() {
        stopWatchingForDragCancel()
        dragWasCancelled = false
        dragCancelMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let keyCode = event.keyCode
            MainActor.assumeIsolated { self?.noteKeyDuringDrag(keyCode) }
            return event
        }
    }

    internal var isWatchingForDragCancel: Bool { dragCancelMonitor != nil }

    // A button still down means the session ended without a release, which only a cancel does.
    internal func takeDragCancel() -> Bool {
        let wasCancelled = dragWasCancelled || isPrimaryButtonDown()
        stopWatchingForDragCancel()
        return wasCancelled
    }

    internal func noteKeyDuringDrag(_ keyCode: UInt16) {
        if keyCode == KeyCode.escape.rawValue { dragWasCancelled = true }
    }

    private func stopWatchingForDragCancel() {
        guard let dragCancelMonitor else { return }
        NSEvent.removeMonitor(dragCancelMonitor)
        self.dragCancelMonitor = nil
    }

    internal func outlineView(_ outlineView: NSOutlineView, pasteboardWriterForItem item: Any) -> NSPasteboardWriting? {
        guard let item = item as? WorkspaceRailItem, let lead = item.lead else { return nil }
        let payload = WorkspaceRailDragPayload(
            workspace: lead.workspace,
            movesConnection: { if case .connection = item.row { return true } else { return false } }()
        )
        guard let data = try? JSONEncoder().encode(payload) else { return nil }
        draggedPayload = payload
        let pasteboardItem = NSPasteboardItem()
        pasteboardItem.setData(data, forType: Self.reorderType)
        return pasteboardItem
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        validateDrop info: NSDraggingInfo,
        proposedItem item: Any?,
        proposedChildIndex index: Int
    ) -> NSDragOperation {
        guard info.draggingSource as? NSOutlineView === outlineView, let payload = payload(from: info) else { return [] }
        let target = item as? WorkspaceRailItem
        guard let drop = resolvedDrop(of: payload, onto: target, childIndex: index) else { return [] }
        if drop.item !== target || drop.childIndex != index {
            outlineView.setDropItem(drop.item, dropChildIndex: drop.childIndex)
        }
        return reordered(payload, into: drop.item, childIndex: drop.childIndex) == nil ? [] : .move
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        acceptDrop info: NSDraggingInfo,
        item: Any?,
        childIndex index: Int
    ) -> Bool {
        guard let payload = payload(from: info),
              let reordered = reordered(payload, into: item as? WorkspaceRailItem, childIndex: index),
              reordered != entries.map(\.id)
        else { return false }
        WorkspaceRailStore.applyVisibleOrder(reordered)
        return true
    }

    private func payload(from info: NSDraggingInfo) -> WorkspaceRailDragPayload? {
        guard let data = info.draggingPasteboard.data(forType: Self.reorderType) else { return nil }
        return try? JSONDecoder().decode(WorkspaceRailDragPayload.self, from: data)
    }

    // Where a proposal lands: a connection between connections, an entry among its own connection's entries, a tile
    // between rows. Nil for a proposal that means neither.
    private func resolvedDrop(
        of payload: WorkspaceRailDragPayload,
        onto item: WorkspaceRailItem?,
        childIndex index: Int
    ) -> (item: WorkspaceRailItem?, childIndex: Int)? {
        switch presentation {
        case .tiles:
            guard let item else { return (nil, index < 0 ? rootItems.count : index) }
            guard let row = rootItems.firstIndex(of: item) else { return nil }
            return (nil, row)
        case .list where payload.movesConnection:
            guard let item else { return (nil, index < 0 ? rootItems.count : index) }
            let parent = outlineView.parent(forItem: item) as? WorkspaceRailItem ?? item
            guard let group = rootItems.firstIndex(of: parent) else { return nil }
            return (nil, item === parent && index < 0 ? group : group + 1)
        case .list:
            let parent = item.flatMap { outlineView.parent(forItem: $0) as? WorkspaceRailItem } ?? item
            guard let parent, case .connection(let connectionId) = parent.row,
                  connectionId == payload.workspace.connectionId else { return nil }
            if item === parent {
                return (parent, index < 0 ? 0 : index)
            }
            guard let item, let position = parent.children.firstIndex(of: item) else { return nil }
            return (parent, position)
        }
    }

    private func reordered(
        _ payload: WorkspaceRailDragPayload,
        into item: WorkspaceRailItem?,
        childIndex index: Int
    ) -> [WorkspaceID]? {
        let order = entries.map(\.id)
        switch presentation {
        case .tiles:
            guard item == nil else { return nil }
            return WorkspaceRailGrouping.movingTile(payload.workspace, aboveRow: index, in: order)
        case .list where payload.movesConnection:
            guard item == nil else { return nil }
            return WorkspaceRailGrouping.movingConnection(payload.workspace.connectionId, toGroupIndex: index, in: order)
        case .list:
            guard let item, case .connection(let connectionId) = item.row,
                  connectionId == payload.workspace.connectionId else { return nil }
            return WorkspaceRailGrouping.movingMember(payload.workspace, toMemberIndex: index, in: order)
        }
    }
}

extension WorkspaceRailViewController: NSOutlineViewDelegate {
    internal func outlineView(_ outlineView: NSOutlineView, heightOfRowByItem item: Any) -> CGFloat {
        guard let item = item as? WorkspaceRailItem else { return rowHeights.entry }
        switch (presentation, item.row) {
        case (.tiles, _):
            return rowHeights.tile(opensGroup: item.opensGroup, closesGroup: item.closesGroup)
        case (.list, .connection):
            let model = WorkspaceRailListRowModel.connection(item.entries, layout: layout)
            return model?.detail == nil ? rowHeights.entry : rowHeights.connectionWithDetail
        case (.list, .entry):
            return rowHeights.entry
        }
    }

    internal func outlineView(_ outlineView: NSOutlineView, shouldShowOutlineCellForItem item: Any) -> Bool {
        false
    }

    internal func outlineView(_ outlineView: NSOutlineView, shouldCollapseItem item: Any) -> Bool {
        false
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        viewFor tableColumn: NSTableColumn?,
        item: Any
    ) -> NSView? {
        guard let item = item as? WorkspaceRailItem, let lead = item.lead else { return nil }
        switch (presentation, item.row) {
        case (.tiles, _):
            let cell = outlineView.makeView(
                withIdentifier: WorkspaceRailCellView.reuseIdentifier,
                owner: self
            ) as? WorkspaceRailCellView ?? WorkspaceRailCellView(frame: .zero)
            cell.configure(entry: lead, layout: layout, opensGroup: item.opensGroup)
            return cell
        case (.list, .connection):
            guard let model = WorkspaceRailListRowModel.connection(item.entries, layout: layout) else { return nil }
            return listCell(in: outlineView, model: model)
        case (.list, .entry):
            return listCell(in: outlineView, model: .entry(lead, layout: layout))
        }
    }

    private func listCell(in outlineView: NSOutlineView, model: WorkspaceRailListRowModel) -> NSView {
        let cell = outlineView.makeView(
            withIdentifier: WorkspaceRailListCellView.reuseIdentifier,
            owner: self
        ) as? WorkspaceRailListCellView ?? WorkspaceRailListCellView(frame: .zero)
        cell.configure(model)
        return cell
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        nextTypeSelectMatchFromItem startItem: Any,
        toItem endItem: Any,
        for searchString: String
    ) -> Any? {
        let rows = (0 ..< outlineView.numberOfRows).map { item(atRow: $0) }
        let match = WorkspaceRailTypeSelect.nextMatch(
            inRows: rows.map { $0?.typeSelectStrings(in: presentation) ?? [] },
            from: outlineView.row(forItem: startItem),
            to: outlineView.row(forItem: endItem),
            search: searchString
        )
        return match == WorkspaceRailTypeSelect.noMatch ? nil : outlineView.item(atRow: match)
    }

    // Selection is the highlight, not the commit: `NSTableView` selects on mouse-down, before a reorder drag starts.
    internal func outlineViewSelectionDidChange(_ notification: Notification) {
        let row = outlineView.selectedRow
        guard row >= 0, !isRestoringSelection else { return }
        // `NSTableView` scrolls the least it can and stops between entries, so the reveal lands on a boundary.
        requestSelectionReveal()
    }
}
