//
//  DataGridViewController.swift
//  TablePro
//

import AppKit
import Combine

// An NSViewController so commitEditing() and discardEditing() are NSEditor's own (probe P1h).
@MainActor
final class DataGridViewController: NSViewController, DataGridMountedView {
    private(set) var model: DataGridModel
    // Bumped by adopt(). A sheet or file-panel callback that began under the outgoing model captures this and drops when it no longer matches, so a tab switch mid-sheet never confirms into the new model.
    private(set) var adoptionEpoch = 0
    let presenter: DataGridCellPresenter
    let container = DataGridContainerView()
    let editingState = DataGridEditingState()
    let menuState = DataGridMenuState()
    let wrapState = DataGridWrapState()
    // Read by responds(to:), which AppKit may ask from outside the main actor's checking; written on the main actor only.
    nonisolated(unsafe) var answersRowHeights = false

    private(set) lazy var selectionSummaryTracker = SelectionSummaryTracker(
        inputProvider: { [weak self] in self?.selectionSummaryInput() }
    )

    var isMirroringSelection = false
    var isApplyingSortDescriptors = false
    var isRebuildingColumns = false
    var pendingHeaderPress: (kind: DataGridPane.Kind, identifier: NSUserInterfaceItemIdentifier)?
    var drawnSelection: GridSelection = .empty
    var effectiveFrozenCount = 0
    var resultColumnIDs: [DataGridColumnID] = []
    var knownWidths: [DataGridColumnID: CGFloat] = [:]
    var knownWidthsSawRows = false
    var savedWidthIDs: Set<DataGridColumnID> = []
    var isAccessibilityRemountScheduled = false
    var mountedAccessibilityColumns = IndexSet()
    var needsViewportRestore = false
    var pendingFocus = false
    var lastDataGridSettings = AppSettingsManager.shared.dataGrid
    var prewarmTask: Task<Void, Never>?
    var prewarmResumeTask: Task<Void, Never>?
    var reorderToolTipOwner: NSString?
    var isFittingHeightScheduled = false
    var pendingPageReveal: NSRect?
    var lastViewportHeight: CGFloat?
    var isRevealingInGrid = false
    var isLiveScrolling = false
    var isTrackingSelectionDrag = false
    var isShowingContextMenu = false
    private var observers: [NSObjectProtocol] = []
    private var cancellables: Set<AnyCancellable> = []
    private var themeCancellable: AnyCancellable?
    private var findCancellable: AnyCancellable?
    private var drawnFindMatch: GridFindState.Match?

    init(model: DataGridModel) {
        self.model = model
        presenter = DataGridCellPresenter(model: model)
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    var main: DataGridPane { container.main }
    var frozen: DataGridPane { container.frozen }
    var panes: [DataGridPane] { container.panes }
    var gridHasFocus: Bool { container.gridHasFocus || model.configuration.drawsFocused }

    // A table that is not wrapping never sees heightOfRow, so it stays the fixed-pitch table it has always been.
    override func responds(to aSelector: Selector!) -> Bool {
        if aSelector == #selector(NSTableViewDelegate.tableView(_:heightOfRow:)) {
            return answersRowHeights
        }
        return super.responds(to: aSelector)
    }

    // MARK: - Lifecycle

    override func loadView() {
        view = container
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        container.controller = self
        for pane in panes {
            pane.tableView.controller = self
            pane.tableView.delegate = self
            pane.tableView.dataSource = self
            let menu = NSMenu()
            menu.delegate = self
            pane.tableView.menu = menu
            pane.tableView.setDraggingSourceOperationMask(.move, forLocal: true)
            pane.tableView.setDraggingSourceOperationMask(.copy, forLocal: false)
        }
        observeEnvironment()
        mount()
    }

    private func mount() {
        model.attach(self)
        presenter.registry.adopt(model.themeScope, in: view.effectiveAppearance)
        observeTheme()
        observeFind()
        applyTableSettings()
        applyWrapMode()
        reloadAll()
        updateEmptyStateView()
        needsViewportRestore = model.store.viewportAnchor != nil
        // Attaching publishes the summary state, which SwiftUI refuses inside the update that made this view.
        DispatchQueue.main.async { [weak self] in
            guard let self, self.model.mountedView === self else { return }
            self.selectionSummaryTracker.attach(self.model.selectionSummary)
        }
    }

    // A representable kept across a model swap moves the grid to the new model instead of rebuilding.
    func adopt(_ newModel: DataGridModel) {
        guard newModel !== model else { return }
        _ = commitCellEditing()
        // The value window follows rows of the outgoing model, which this grid stops hearing about.
        releasePoppedOutEditor()
        // Its Apply resolves the column against `self.model`, so a filter left open would hit the new model's column.
        dismissValueFilterPopover()
        // A value load in flight for the outgoing model must not run its command's retry against the new one.
        menuState.loader.invalidate()
        saveViewportAnchor()
        model.detach(self)
        model = newModel
        adoptionEpoch &+= 1
        presenter.adopt(newModel)
        drawnSelection = .empty
        resultColumnIDs = []
        knownWidths = [:]
        knownWidthsSawRows = false
        savedWidthIDs = []
        pendingPageReveal = nil
        wrapState.geometry = nil
        mount()
        // The summary state is shared across the tab models, so attach() no-ops on the swap; recompute for the new selection.
        selectionSummaryTracker.selectionDidChange()
    }

    // False once adopt() has swapped the model since `epoch` was captured: a sheet or file-panel callback that resolves through self.model must bail.
    func isCurrentAdoption(_ epoch: Int) -> Bool { adoptionEpoch == epoch }

    // A new mount of the same model can arrive before this one goes, so only the current mount writes the anchor.
    func dismantle() {
        _ = commitCellEditing()
        releasePoppedOutEditor()
        dismissValueFilterPopover()
        if model.mountedView === self {
            saveViewportAnchor()
        }
        model.detach(self)
        prewarmTask?.cancel()
        prewarmTask = nil
        prewarmResumeTask?.cancel()
        prewarmResumeTask = nil
        pendingPageReveal = nil
        observers.forEach(NotificationCenter.default.removeObserver)
        observers.removeAll()
        cancellables.removeAll()
        themeCancellable = nil
        findCancellable = nil
        selectionSummaryTracker.cancel()
        selectionSummaryTracker.attach(nil)
        container.tearDown()
    }

    func containerDidMoveToWindow() {
        guard view.window != nil else { return }
        if pendingFocus {
            pendingFocus = false
            focus()
        }
        container.refreshFocus()
    }

    func containerDidLayout() {
        if resolveEffectiveFrozenCount() != effectiveFrozenCount {
            updateFrozenPane()
            redrawVisibleRows()
        }
        updateReorderToolTip()
        if needsViewportRestore, main.scrollView.contentView.bounds.height > 0 {
            needsViewportRestore = false
            applyStagedViewport()
        }
        updateFittingHeight()
        measureViewportRows()
        scheduleAccessibilityRemount()
        if pendingPageReveal != nil {
            // The page scrolls once its own layout is done, so its document already holds the grid's new height.
            DispatchQueue.main.async { [weak self] in self?.performPageReveal() }
        }
    }

    // MARK: - DataGridMountedView

    var isEditing: Bool { isEditingCell }
    var holdsUnstagedDraft: Bool { editingState.poppedOutSession?.isEdited == true || holdsRefusedDraft }
    var holdsRefusedDraft: Bool {
        let state = editingState
        return holdsRefusedCellText
            || state.typedPopoverHoldsOwnDraft
            || state.typedPopoverSession?.holdsUnstageableDraft == true && state.typedPopoverSpill == nil
    }

    // A cell editor's text the column takes no value from, as a NOT NULL UUID cell left empty: its commit would end
    // the editor and beep, and the text would be gone with the cell still reading as unchanged.
    private var holdsRefusedCellText: Bool {
        guard let session = editingState.session else { return false }
        let text: String
        switch session.editor {
        case .field:
            text = currentFieldText()
        case .textPopover:
            guard let popover = editingState.textPopover else { return false }
            text = popover.textView.string
        }
        return text != session.originalText && Self.refusesEntry(text, for: session.target, in: model)
    }

    // An open context menu acts on the row ids it was built from, which a reload hands to other rows.
    var holdsTransientUI: Bool {
        let state = editingState
        return isShowingContextMenu || state.textPopover != nil || state.typedPopover != nil
            || state.poppedOutEditor != nil || state.foreignKeyPreview?.isShown == true
            || menuState.valueFilterPopover != nil
    }

    var isTrackingInteraction: Bool { isLiveScrolling || isTrackingSelectionDrag }

    @discardableResult
    func beginEditing(row: Int, displayColumn: Int) -> Bool {
        beginEditingCell(row: row, displayColumn: displayColumn)
    }

    override func commitEditing() -> Bool {
        commitCellEditing()
    }

    override func discardEditing() {
        discardCellEditing()
    }

    @discardableResult
    func focus() -> Bool {
        guard let window = view.window else {
            pendingFocus = true
            return false
        }
        return window.makeFirstResponder(main.tableView)
    }

    func gridFocusDidChange() {
        let hasFocus = gridHasFocus
        for pane in panes {
            pane.tableView.enumerateAvailableRowViews { rowView, _ in
                rowView.isEmphasized = hasFocus
                (rowView as? DataGridRowView)?.redrawCells()
            }
        }
    }

    // MARK: - Environment

    private func observeEnvironment() {
        AppEvents.shared.dataGridSettingsChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.dataGridSettingsDidChange() }
            .store(in: &cancellables)
        AppEvents.shared.valueColorSettingsChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.valueColorSettingsDidChange() }
            .store(in: &cancellables)
        AppEvents.shared.systemTimeZoneChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.reformatText() }
            .store(in: &cancellables)

        let center = NotificationCenter.default
        // Deferred off the accessibility query that raised the flag: rebuilding rows inside it re-enters AppKit's walk.
        observers.append(center.addObserver(forName: DataGridAccessibility.didActivateNotification, object: nil, queue: nil) { [weak self] _ in
            Task { @MainActor [weak self] in self?.remountAccessibilityCells() }
        })
        let scrollView = main.scrollView
        observers.append(center.addObserver(forName: NSScrollView.willStartLiveScrollNotification, object: scrollView, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.isLiveScrolling = true
                self?.pausePrewarm()
            }
        })
        observers.append(center.addObserver(forName: NSScrollView.didEndLiveScrollNotification, object: scrollView, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.isLiveScrolling = false
                self?.schedulePrewarmResume()
            }
        })
    }

    // objectWillChange fires before the value moves, so the current match is read on the next turn.
    private func observeFind() {
        drawnFindMatch = model.find.currentMatch
        findCancellable = model.find.objectWillChange.sink { [weak self] _ in
            DispatchQueue.main.async { [weak self] in self?.findStateDidChange() }
        }
    }

    private func findStateDidChange() {
        let match = model.find.currentMatch
        guard match != drawnFindMatch else { return }
        let rows = IndexSet([drawnFindMatch, match].compactMap { $0.flatMap { model.displayIndex(of: $0.rowID) } })
        drawnFindMatch = match
        redrawRows(rows)
    }

    private func observeTheme() {
        themeCancellable = model.themeScope.changes
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.themeDidChange() }
    }

    // Also fires for Accent, Highlight, Increase Contrast and the grid font, none of which moves a value: repaint, never reload.
    func themeDidChange() {
        presenter.registry.preparePalette(in: view.effectiveAppearance)
        for pane in panes {
            DataGridBodyChrome.applyThemeColors(to: pane.tableView, scope: model.themeScope)
            pane.headerView.needsDisplay = true
        }
        applyRowHeight()
        applyRowNumberWidth()
        refreshHeaders()
        redrawVisibleRows()
        syncWrapGeometry()
    }

    private func dataGridSettingsDidChange() {
        let settings = AppSettingsManager.shared.dataGrid
        let previous = lastDataGridSettings
        lastDataGridSettings = settings
        presenter.registry.reloadSettings(settings)
        applyRowHeight()
        if previous.showAlternateRows != settings.showAlternateRows {
            panes.forEach { $0.tableView.usesAlternatingRowBackgroundColors = settings.showAlternateRows }
            panes.forEach { $0.tableView.needsDisplay = true }
            redrawVisibleRows()
        }
        if previous.defaultSortDirection != settings.defaultSortDirection {
            reconcileColumns()
            refreshHeaders()
        }
        if previous.dateFormat != settings.dateFormat
            || previous.nullDisplay != settings.nullDisplay
            || previous.enableSmartValueDetection != settings.enableSmartValueDetection {
            reformatText()
        } else if previous.showInvisibleCharacters != settings.showInvisibleCharacters {
            redrawVisibleRows()
        }
        syncWrapGeometry()
    }

    private func valueColorSettingsDidChange() {
        let settings = AppSettingsManager.shared.valueColors
        guard settings.colorsValuesByType != presenter.registry.colorsValuesByType else { return }
        presenter.registry.reloadValueColors(settings)
        redrawVisibleRows()
    }

    // Rebuilds every formatted string: the date format, NULL text or smart detection moved, or the Mac's time zone did.
    func reformatText() {
        model.display.cache.removeAll()
        redrawVisibleRows()
        noteAllRowHeights()
        startBackgroundPrewarm()
    }

    func applyTableSettings() {
        if presenter.registry.scope !== model.themeScope {
            presenter.registry.adopt(model.themeScope, in: view.effectiveAppearance)
            observeTheme()
        }
        let configuration = model.configuration
        let settings = AppSettingsManager.shared.dataGrid
        for pane in panes {
            let table = pane.tableView
            DataGridBodyChrome.applyThemeColors(to: table, scope: model.themeScope)
            table.usesAlternatingRowBackgroundColors = settings.showAlternateRows
            table.toolTip = configuration.isEditable ? nil : configuration.editRefusalMessage
            applyRowReorder(configuration.rowReorder, to: table)
        }
        main.tableView.setAccessibilityLabel(configuration.accessibilityLabel ?? String(localized: "Data grid"))
        main.scrollView.fitsRows = configuration.fitsRows
        container.followsPageScroll = configuration.fitsRows
        applyRowHeight()
    }

    private func applyRowReorder(_ reorder: DataGridRowReorder, to table: DataGridTableView) {
        let hasType = table.registeredDraggedTypes.contains(Self.rowDragType)
        if reorder.isEnabled, !hasType {
            table.registerForDraggedTypes([Self.rowDragType])
            table.draggingDestinationFeedbackStyle = .regular
        } else if !reorder.isEnabled, hasType {
            let remaining = table.registeredDraggedTypes.filter { $0 != Self.rowDragType }
            table.unregisterDraggedTypes()
            if !remaining.isEmpty {
                table.registerForDraggedTypes(remaining)
            }
        }
    }

    static let rowDragType = NSPasteboard.PasteboardType("com.TablePro.rowDrag")

    // The row number is the handle a reorder drag starts from, so it carries the reason a drag is withheld.
    func updateReorderToolTip() {
        let table = frozen.tableView
        table.removeAllToolTips()
        reorderToolTipOwner = nil
        guard let reason = model.configuration.rowReorder.unavailableReason, frozen.hasRowNumberColumn else { return }
        let owner = reason as NSString
        reorderToolTipOwner = owner
        _ = table.addToolTip(table.rect(ofColumn: 0), owner: owner, userData: nil)
    }

    // MARK: - Rows

    func redrawVisibleRows() {
        for pane in panes {
            pane.tableView.enumerateAvailableRowViews { rowView, _ in
                (rowView as? DataGridRowView)?.redrawCells()
            }
        }
    }

    // Only rows AppKit holds a view for can need a repaint, so a select-all over a large result costs the prepared rows.
    func redrawRows(_ rows: IndexSet) {
        guard !rows.isEmpty else { return }
        for pane in panes {
            pane.tableView.enumerateAvailableRowViews { rowView, row in
                guard rows.contains(row) else { return }
                (rowView as? DataGridRowView)?.redrawCells()
            }
        }
    }

    func rowTint(forRow row: Int) -> NSColor? {
        let rows = model.rows
        guard let rowModel = model.order.row(at: row, in: rows) else { return nil }
        presenter.prepareRowState(rows: rows)
        return presenter.visualState(of: rowModel).tint(in: model.themeScope)
    }

    // MARK: - Selection summary

    // Only a range of two or more cells has a summary; a clicked or picked row spans its cells without choosing them.
    private func selectionSummaryInput() -> SelectionSummaryInput? {
        let selection = model.selection
        guard selection.mode == .cells, selection.hasMultipleCells else { return nil }
        let rows = model.rows
        let changeState = model.changeState
        let policy = model.dataSource?.gridSummaryColumnPolicy() ?? .derived(
            columnTypes: rows.columnTypes,
            displayFormats: model.store.displayFormats,
            columnCount: rows.columns.count
        )
        return SelectionSummaryInput(
            selection: selection,
            tableRows: rows,
            displayIDs: model.order.filteredIDs,
            dataColumnsByDisplayPosition: model.columns.columns.map(\.dataIndex),
            policy: policy,
            deletedRowIDs: changeState?.deletedRowIDs ?? [],
            defaultedCells: changeState?.defaultedCells(in: rows) ?? [:]
        )
    }
}
