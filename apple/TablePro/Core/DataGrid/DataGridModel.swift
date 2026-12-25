import AppKit
import Combine
import TableProPluginKit
import TableProTheme

@MainActor
protocol DataGridMountedView: AnyObject {
    func apply(_ change: DataGridChange)
    func selectionDidChange()
    func configurationDidChange()
    func reveal(row: Int, displayColumn: Int?)
    func revealColumn(_ displayColumn: Int)
    func sortDidChange()
    func summaryRulesDidChange()
    func viewportSample() -> (row: Int, offset: CGFloat)?
    func emptyStateDidChange()
    @discardableResult func beginEditing(row: Int, displayColumn: Int) -> Bool
    var isEditing: Bool { get }
    // Text in a detached value window, or a refused draft, that is not staged.
    var holdsUnstagedDraft: Bool { get }
    // A commit would end the editor and lose its text: a cell's text its column refuses, hex that does not parse, or an
    // edit in an array or vector editor, which stages only from its own Done.
    var holdsRefusedDraft: Bool { get }
    // A viewer, the value filter or the foreign key preview: a reload closes or repoints each of them.
    var holdsTransientUI: Bool { get }
    // A live scroll or a selection drag, which a reload would move rows under.
    var isTrackingInteraction: Bool { get }
    func commitEditing() -> Bool
    func discardEditing()
    @discardableResult func focus() -> Bool
    // Where a popover about a column (statistics, value filter) points.
    func anchor(forColumn displayColumn: Int) -> (view: NSView, rect: NSRect)?
}

extension DataGridMountedView {
    var holdsUnstagedDraft: Bool { false }
    var holdsRefusedDraft: Bool { false }
    var holdsTransientUI: Bool { false }
    var isTrackingInteraction: Bool { false }
    func emptyStateDidChange() {}
}

// The two revisions the status bar reads: the selected-row count rides `selection`, the displayed-row count `display`.
struct DataGridStatusCountRevision: Equatable, Sendable {
    let selection: Int
    let display: Int
}

@MainActor
final class DataGridModel: ObservableObject {
    let id = UUID()
    weak var dataSource: (any DataGridDataSource)?
    weak var actions: (any DataGridActions)?
    let store: any DataGridStateStore
    let display = DataGridDisplayState()
    let find = GridFindState()
    let selectionSummary: SelectionSummaryState?

    var configuration: DataGridConfiguration {
        didSet {
            guard configuration != oldValue else { return }
            mountedView?.configurationDidChange()
            editabilityRevision &+= 1
        }
    }

    var themeScope: ThemeScope {
        didSet { mountedView?.configurationDidChange() }
    }

    // Shown only while the grid holds no rows, so an added row replaces it at once.
    var emptyState: DataGridEmptyState? {
        didSet {
            guard emptyState != oldValue else { return }
            mountedView?.emptyStateDidChange()
        }
    }

    private(set) var columns: DataGridColumnSet = .empty
    private(set) var order: DataGridRowOrder = .unfiltered
    private(set) var selection: GridSelection = .empty

    @Published private(set) var displayRevision = 0
    @Published private(set) var selectionRevision = 0
    @Published private(set) var editabilityRevision = 0
    // What a fitsRows grid needs to show every row; the mounted view measures it.
    @Published private(set) var fittingHeight: CGFloat = 0

    private(set) weak var mountedView: (any DataGridMountedView)?
    private var orderRevision = 0

    private let schemaRegistry: SchemaRegistryCache
    private var schemaObservers: Set<AnyCancellable> = []
    private var staleSchemaColumns: Set<Int> = []
    // Per connection, per data index: what each row a filter kept showed before its registry switched.
    private var registrySwitchSnapshots: [UUID: [Int: [RowID: String]]] = [:]

    init(
        store: any DataGridStateStore = InMemoryDataGridStateStore(),
        configuration: DataGridConfiguration = DataGridConfiguration(),
        themeScope: ThemeScope = .live,
        selectionSummary: SelectionSummaryState? = nil,
        schemaRegistry: SchemaRegistryCache = .shared
    ) {
        self.store = store
        self.configuration = configuration
        self.themeScope = themeScope
        self.selectionSummary = selectionSummary
        self.schemaRegistry = schemaRegistry
        observeSchemas()
    }

    // MARK: - Rows

    var rows: TableRows { dataSource?.gridRows ?? TableRows() }
    var changeState: AnyChangeManager? { dataSource?.gridChangeState }
    var rowCount: Int { order.count(in: rows) }

    // Fires when the selected-row count or the displayed-row set may have moved. A reader that shows only those, the
    // status bar, subscribes here instead of observing the whole model, so an editability or fitting-height publish
    // does not rebuild it. The value carries the two revisions so the subscriber needs no main-actor read of its own.
    var statusCountRevisions: AnyPublisher<DataGridStatusCountRevision, Never> {
        $selectionRevision.combineLatest($displayRevision)
            .map { DataGridStatusCountRevision(selection: $0, display: $1) }
            .eraseToAnyPublisher()
    }

    func rowID(at displayIndex: Int) -> RowID? {
        order.rowID(at: displayIndex, in: rows)
    }

    func row(at displayIndex: Int) -> Row? {
        order.row(at: displayIndex, in: rows)
    }

    func displayIndex(of rowID: RowID) -> Int? {
        order.displayIndex(of: rowID, in: rows)
    }

    // The row number the gutter, VoiceOver and a value window show: the number the row has with no filter, page
    // offset included, so a value filter hides rows and never renumbers them.
    func rowNumber(atDisplayRow displayIndex: Int) -> Int? {
        let rows = rows
        guard let id = order.rowID(at: displayIndex, in: rows) else { return nil }
        if let number = dataSource?.gridRowNumber(of: id) { return number }
        let offset = dataSource?.gridRowNumberOffset ?? 0
        guard order.isFiltered else { return offset + displayIndex + 1 }
        return rows.index(of: id).map { offset + $0 + 1 }
    }

    var rowNumberCeiling: Int {
        dataSource?.gridRowNumberCeiling ?? (dataSource?.gridRowNumberOffset ?? 0) + rows.count
    }

    func reloadRows() {
        let current = rows
        prefetchSchemas(in: current, storageRows: nil, retryingFailures: true)
        store.valueFilter = store.valueFilter.remapped(toColumns: current.columns)
        columns = DataGridColumnSet(tableRows: current, layout: store.columnLayout)
        order = resolveOrder(in: current)
        display.cache.removeAll()
        restoreSelection(in: current)
        displayRevision &+= 1
        mountedView?.apply(.reload)
        refreshFind()
    }

    func apply(_ delta: Delta) {
        if delta == .fullReplace {
            reloadRows()
            return
        }
        if delta == .columnMetadataChanged {
            applyColumnMetadata()
            return
        }
        let current = rows
        switch delta {
        case .rowsInserted(let inserted):
            prefetchSchemas(in: current, storageRows: inserted, retryingFailures: false)
        case .columnsReplaced:
            prefetchSchemas(in: current, storageRows: nil, retryingFailures: false)
        case .cellChanged(let row, _):
            prefetchSchemas(in: current, storageRows: IndexSet(integer: row), retryingFailures: false)
        case .cellsChanged(let positions):
            prefetchSchemas(in: current, storageRows: IndexSet(positions.map(\.row)), retryingFailures: false)
        case .rowsRemoved, .columnMetadataChanged, .fullReplace:
            break
        }
        if delta.changesRowSet || delta == .columnsReplaced {
            if delta == .columnsReplaced {
                columns = DataGridColumnSet(tableRows: current, layout: store.columnLayout)
            }
            let previous = order
            order = resolveOrder(in: current)
            let change = DataGridChange.from(delta, order: previous, rows: current, columns: columns)
            if change == .reload || change == .columnsChanged {
                display.cache.removeAll()
            }
            restoreSelection(in: current)
            displayRevision &+= 1
            mountedView?.apply(change)
            refreshFind(after: delta, in: current, previousOrder: previous)
            return
        }
        let change = DataGridChange.from(delta, order: order, rows: current, columns: columns)
        guard !change.isNone else { return }
        if case .rowsUpdated(let displayRows, _) = change {
            for displayRow in displayRows {
                if let id = order.rowID(at: displayRow, in: current) {
                    display.cache.clearValues(forID: id)
                }
            }
        }
        // An edited row stays where the filter put it until the filter or the row set changes (#2667).
        mountedView?.apply(change)
        refreshFind(after: delta, in: current)
    }

    // What a column offers moved, never the text in its cells, so the order, the cache and find all stand.
    private func applyColumnMetadata() {
        columns = DataGridColumnSet(tableRows: rows, layout: store.columnLayout)
        displayRevision &+= 1
        mountedView?.apply(.columnMetadataChanged)
    }

    // An open find bar reads again only the cells the delta wrote and the rows that now show and did not before;
    // one that left drops its matches.
    private func refreshFind(after delta: Delta, in current: TableRows, previousOrder: DataGridRowOrder? = nil) {
        guard find.isVisible else { return }
        var written: [RowID: IndexSet] = [:]
        var added: [RowID] = []
        switch delta {
        case .cellChanged(let row, let column):
            if current.rows.indices.contains(row) {
                written[current.rows[row].id] = IndexSet(integer: column)
            }
        case .cellsChanged(let positions):
            for position in positions where current.rows.indices.contains(position.row) {
                written[current.rows[position.row].id, default: []].insert(position.column)
            }
        case .rowsInserted(let inserted):
            added = inserted.compactMap { current.rows.indices.contains($0) ? current.rows[$0].id : nil }
        case .rowsRemoved, .columnMetadataChanged:
            break
        case .columnsReplaced, .fullReplace:
            refreshFind()
            return
        }
        // A filtered order resolved again can bring back a row hidden since an edit, which no refresh read then.
        if let previousOrder, let shown = order.filteredIDs {
            added += shown.filter { previousOrder.displayIndex(of: $0, in: current) == nil }
        }
        refreshFind(writtenCells: written, addedRows: added)
    }

    private func resolveOrder(in rows: TableRows) -> DataGridRowOrder {
        let ids = GridDisplayOrderResolver.resolve(
            tableRows: rows,
            valueFilter: store.valueFilter,
            displayFormats: store.displayFormats,
            databaseType: configuration.traits.databaseType
        )
        orderRevision &+= 1
        return DataGridRowOrder(filteredIDs: ids, revision: orderRevision)
    }

    // MARK: - Selection

    var selectedRowIDs: [RowID] {
        order.rowIDs(atDisplayIndexes: selection.affectedRows, in: rows)
    }

    // Built once per selection or row-set change and memoized, so a reader that runs every SwiftUI pass (JSON, Map)
    // takes the runs without rewalking a million-row selection each time.
    private var selectedRowRunsCache: (selection: Int, display: Int, runs: RowIDRuns)?

    var selectedRowRuns: RowIDRuns {
        if let cache = selectedRowRunsCache, cache.selection == selectionRevision, cache.display == displayRevision {
            return cache.runs
        }
        let runs = order.rowIDRuns(atDisplayIndexes: selection.affectedRows, in: rows)
        selectedRowRunsCache = (selectionRevision, displayRevision, runs)
        return runs
    }

    var activeCell: (rowID: RowID, column: DataGridColumn)? {
        guard let active = selection.activeCell,
              let rowID = order.rowID(at: active.row, in: rows),
              let column = columns.column(at: active.displayColumn) else { return nil }
        return (rowID, column)
    }

    func setSelection(_ newSelection: GridSelection) {
        let clamped = newSelection.clamped(rowLimit: rowCount, columnLimit: columns.count)
        guard clamped != selection else { return }
        selection = clamped
        store.selectionSnapshot = GridSelectionSnapshot(clamped, order: order, rows: rows, columns: columns)
        selectionRevision &+= 1
        mountedView?.selectionDidChange()
    }

    // Selects the cell's row and puts the cursor on the cell, which is what a click does.
    func selectCell(_ cell: GridCoord) {
        setSelection(GridSelectionReducer.cursor(cell, in: GridSelectionContext(rowCount: rowCount, columnCount: columns.count)))
    }

    func selectRows(_ rowIDs: [RowID]) {
        let current = rows
        var rects: [GridRect] = []
        let lastColumn = max(columns.count - 1, 0)
        for range in order.displayIndexes(of: rowIDs, in: current).rangeView {
            rects.append(GridRect(rows: range.lowerBound...(range.upperBound - 1), columns: 0...lastColumn))
        }
        let active = rects.first.map { GridCoord(row: $0.rows.lowerBound, displayColumn: selection.activeCell?.displayColumn ?? 0) }
        setSelection(GridSelection(rectangles: rects, activeCell: active, anchor: active, mode: rects.isEmpty ? .cells : .rows))
    }

    // Takes back a selection kept by identity, so a cell cursor stays a cursor on its own column.
    func select(_ snapshot: GridSelectionSnapshot) {
        let resolved = snapshot.resolved(order: order, rows: rows, columns: columns)
        setSelection(resolved.rectangles.isEmpty && resolved.activeCell == nil ? .empty : resolved)
    }

    func clearSelection() {
        setSelection(.empty)
    }

    // The change that follows tells the view: a selection moved ahead of it would end an open edit.
    private func restoreSelection(in rows: TableRows) {
        let resolved = store.selectionSnapshot
            .resolved(order: order, rows: rows, columns: columns)
            .clamped(rowLimit: order.count(in: rows), columnLimit: columns.count)
        guard resolved != selection else { return }
        selection = resolved
        selectionRevision &+= 1
    }

    // MARK: - View state

    func setSort(_ sort: SortState) {
        guard sort != store.sortState else { return }
        store.sortState = sort
        actions?.gridSortDidChange(sort)
        mountedView?.sortDidChange()
    }

    // An owner changed or declined a sort outside the header; the header re-reads it.
    func sortStateDidChange() {
        mountedView?.sortDidChange()
    }

    func setValueFilter(_ filter: GridValueFilterState) {
        guard filter != store.valueFilter else { return }
        guard let actions else {
            applyValueFilter(filter)
            return
        }
        actions.gridConfirmDisplayOrderChange { [weak self] in
            self?.applyValueFilter(filter)
        }
    }

    private func applyValueFilter(_ filter: GridValueFilterState) {
        store.valueFilter = filter
        let current = rows
        order = resolveOrder(in: current)
        restoreSelection(in: current)
        displayRevision &+= 1
        mountedView?.apply(.reload)
        refreshFind()
    }

    func updateColumnLayout(_ mutate: (inout ColumnLayoutState) -> Void) {
        var layout = store.columnLayout
        mutate(&layout)
        guard layout != store.columnLayout else { return }
        store.columnLayout = layout
        let current = rows
        let rebuilt = DataGridColumnSet(tableRows: current, layout: layout)
        if rebuilt != columns {
            let snapshot = store.selectionSnapshot
            columns = rebuilt
            selection = snapshot.resolved(order: order, rows: current, columns: rebuilt)
                .clamped(rowLimit: rowCount, columnLimit: rebuilt.count)
            selectionRevision &+= 1
            mountedView?.apply(.columnsChanged)
            mountedView?.selectionDidChange()
            refreshFind()
        } else {
            mountedView?.apply(.columnsChanged)
        }
    }

    func setDisplayFormat(_ format: ValueDisplayFormat?, for column: DataGridColumn) {
        let current = rows
        let previous = displayFormat(for: column)
        guard previous != format else { return }
        store.displayFormats = DisplayFormatArray.setting(
            format, at: column.dataIndex, in: store.displayFormats, columnCount: current.columns.count
        )
        // Before the remap reads it: another connection may have loaded the schemas already.
        prefetchSchemas(in: current, storageRows: nil, retryingFailures: true)
        // A filter stores the shown text, so the values the user picked follow the new format.
        if let remapped = remappedValueFilter(
            dataIndex: column.dataIndex, name: column.name, type: column.type, from: previous, to: format, in: current
        ) {
            store.valueFilter = remapped
        }
        redrawFormatted([column.dataIndex], in: current)
    }

    // Hidden columns too: their cached text and filters outlive the hiding.
    private func redrawFormatted(_ dataIndexes: Set<Int>, in current: TableRows) {
        display.cache.clearValues(forDataIndexes: dataIndexes)
        if dataIndexes.contains(where: { store.valueFilter.filter(forColumn: $0) != nil }) {
            order = resolveOrder(in: current)
            restoreSelection(in: current)
            displayRevision &+= 1
            mountedView?.apply(.reload)
        } else {
            let positions = IndexSet(columns.columns.filter { dataIndexes.contains($0.dataIndex) }.compactMap {
                columns.displayPosition(of: $0.id)
            })
            if !positions.isEmpty {
                mountedView?.apply(.columnBandReformatted(positions))
            }
        }
        refreshFind()
    }

    // MARK: - Wrap

    // Only a grid that offers the command wraps, whatever its store holds.
    var wrapsText: Bool {
        configuration.commands.contains(.wrapText) && store.wrapsText
    }

    // The cached text is flattened or keeps its breaks by this flag, so it goes with the change, mounted or not.
    func setWrapsText(_ wraps: Bool) {
        guard configuration.commands.contains(.wrapText), wraps != store.wrapsText, commitEditing() else { return }
        store.wrapsText = wraps
        display.keepsLineBreaks = wraps
        display.cache.removeAll()
        mountedView?.configurationDidChange()
    }

    // MARK: - Schemas

    private func observeSchemas() {
        let center = NotificationCenter.default
        center.publisher(for: SchemaRegistryCache.didChange)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] notification in
                guard let connectionID = notification.userInfo?[SchemaRegistryCache.connectionIDKey] as? UUID else { return }
                MainActor.assumeIsolated {
                    self?.schemasDidChange { $0 == .schemaRegistry(connectionID: connectionID) }
                }
            }
            .store(in: &schemaObservers)
        // Delivered where it is posted, the main actor, before the switch it announces.
        center.publisher(for: SchemaRegistryCache.willSwitch)
            .sink { [weak self] notification in
                guard let connectionID = notification.userInfo?[SchemaRegistryCache.connectionIDKey] as? UUID else { return }
                MainActor.assumeIsolated { self?.registryWillSwitch(connectionID) }
            }
            .store(in: &schemaObservers)
        center.publisher(for: AvroSchemaStore.didRestoreSchema)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] notification in
                guard let schemaID = notification.userInfo?[AvroSchemaStore.schemaIDKey] as? String else { return }
                MainActor.assumeIsolated {
                    self?.schemasDidChange { $0 == .avro(schemaID: schemaID) }
                }
            }
            .store(in: &schemaObservers)
        center.publisher(for: ProtobufSchemaStore.didRestoreSchema)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] notification in
                guard let schemaID = notification.userInfo?[ProtobufSchemaStore.schemaIDKey] as? String else { return }
                MainActor.assumeIsolated {
                    self?.schemasDidChange {
                        if case .protobufSchema(schemaID, _) = $0 { return true }
                        return false
                    }
                }
            }
            .store(in: &schemaObservers)
    }

    // Coalesced to one redraw per run loop turn, since a page of values can name many schemas.
    func schemasDidChange(matching matches: (ValueDisplayFormat) -> Bool) {
        let wasEmpty = staleSchemaColumns.isEmpty
        for (dataIndex, format) in store.displayFormats.enumerated() {
            if let format, matches(format) { staleSchemaColumns.insert(dataIndex) }
        }
        guard wasEmpty, !staleSchemaColumns.isEmpty else { return }
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated { self?.redrawStaleSchemaColumns() }
        }
    }

    private func redrawStaleSchemaColumns() {
        let current = rows
        followRegistrySwitches(in: current)
        let stale = staleSchemaColumns.filter { $0 < current.columns.count }
        staleSchemaColumns = []
        guard !stale.isEmpty else { return }
        let formats = store.displayFormats
        // The format is the same, but the values move from the stored bytes to decoded text, and a filter has to follow.
        for dataIndex in stale.sorted() {
            let type = dataIndex < current.columnTypes.count ? current.columnTypes[dataIndex] : nil
            let format = dataIndex < formats.count ? formats[dataIndex] : nil
            if let remapped = remappedValueFilter(
                dataIndex: dataIndex, name: current.columns[dataIndex], type: type, from: nil, to: format, in: current
            ) {
                store.valueFilter = remapped
            }
        }
        redrawFormatted(stale, in: current)
    }

    private func prefetchSchemas(in current: TableRows, storageRows: IndexSet?, retryingFailures: Bool) {
        let databaseType = configuration.traits.databaseType
        var wanted: [UUID: Set<UInt32>] = [:]
        for (dataIndex, format) in store.displayFormats.enumerated() {
            guard case .schemaRegistry(let connectionID)? = format else { continue }
            let type = dataIndex < current.columnTypes.count ? current.columnTypes[dataIndex] : nil
            guard format?.isApplicable(to: type, databaseType: databaseType) == true else { continue }
            let holdsBytes = BinaryValueBytes.holdsBytes(columnType: type)
            var ids = wanted[connectionID, default: []]
            func collect(_ row: Row) {
                guard dataIndex < row.values.count,
                      let id = Self.schemaID(of: row.values[dataIndex], holdsBytes: holdsBytes) else { return }
                ids.insert(id)
            }
            if let storageRows {
                for index in storageRows where index < current.count {
                    if let row = current.materializedRow(at: index) { collect(row) }
                }
            } else {
                current.forEachRow { _, row in collect(row) }
            }
            wanted[connectionID] = ids
        }
        for (connectionID, ids) in wanted {
            if schemaRegistry.prefetch(connectionID: connectionID, schemaIDs: ids, retryingFailures: retryingFailures) {
                followRegistrySwitches(in: current)
            }
        }
    }

    private func registryWillSwitch(_ connectionID: UUID) {
        let current = rows
        let databaseType = configuration.traits.databaseType
        for (dataIndex, format) in store.displayFormats.enumerated() where format == .schemaRegistry(connectionID: connectionID) {
            guard let filter = store.valueFilter.filter(forColumn: dataIndex) else { continue }
            let type = dataIndex < current.columnTypes.count ? current.columnTypes[dataIndex] : nil
            var shown: [RowID: String] = [:]
            current.forEachRow { _, row in
                guard dataIndex < row.values.count, row.values[dataIndex] != .null else { return }
                let text = GridDisplayOrderResolver.displayValue(
                    row.values[dataIndex], columnType: type, displayFormat: format, databaseType: databaseType
                )
                if filter.selectedValues.contains(text) { shown[row.id] = text }
            }
            if !shown.isEmpty { registrySwitchSnapshots[connectionID, default: [:]][dataIndex] = shown }
        }
    }

    // A switched registry reads the same bytes differently, so the rows a filter kept stay kept under their new text.
    private func followRegistrySwitches(in current: TableRows) {
        guard !registrySwitchSnapshots.isEmpty else { return }
        let snapshots = registrySwitchSnapshots
        registrySwitchSnapshots = [:]
        let databaseType = configuration.traits.databaseType
        for (dataIndex, shown) in snapshots.values.flatMap({ $0 }) {
            guard let existing = store.valueFilter.filter(forColumn: dataIndex), dataIndex < current.columns.count else { continue }
            let type = dataIndex < current.columnTypes.count ? current.columnTypes[dataIndex] : nil
            let format = displayFormatAt(dataIndex)
            var removed = Set<String>()
            var added = Set<String>()
            for (rowID, old) in shown {
                guard let row = current.row(withID: rowID), dataIndex < row.values.count else { continue }
                let new = GridDisplayOrderResolver.displayValue(
                    row.values[dataIndex], columnType: type, displayFormat: format, databaseType: databaseType
                )
                if new != old {
                    removed.insert(old)
                    added.insert(new)
                }
            }
            var selected = existing.selectedValues
            selected.subtract(removed)
            selected.formUnion(added)
            guard selected != existing.selectedValues else { continue }
            var filter = store.valueFilter
            filter.set(
                ColumnValueFilter(selectedValues: selected, includesNull: existing.includesNull),
                columnName: current.columns[dataIndex],
                forColumn: dataIndex
            )
            store.valueFilter = filter
        }
    }

    private func displayFormatAt(_ dataIndex: Int) -> ValueDisplayFormat? {
        let formats = store.displayFormats
        return dataIndex < formats.count ? formats[dataIndex] : nil
    }

    private static func schemaID(of value: PluginCellValue, holdsBytes: Bool) -> UInt32? {
        switch value {
        case .null:
            return nil
        case .bytes(let data):
            return SchemaRegistryFrame.schemaID(prefix: data)
        case .text(let text):
            let head = String(String.UnicodeScalarView(text.unicodeScalars.prefix(SchemaRegistryFrame.headerLength)))
            return BinaryValueBytes.data(of: head, holdsBytes: holdsBytes).flatMap { SchemaRegistryFrame.schemaID(prefix: $0) }
        }
    }

    private func remappedValueFilter(
        dataIndex: Int,
        name: String,
        type: ColumnType?,
        from oldFormat: ValueDisplayFormat?,
        to newFormat: ValueDisplayFormat?,
        in rows: TableRows
    ) -> GridValueFilterState? {
        guard let existing = store.valueFilter.filter(forColumn: dataIndex) else { return nil }
        let databaseType = configuration.traits.databaseType
        var removed = Set<String>()
        var added = Set<String>()
        rows.forEachRow { _, row in
            guard dataIndex < row.values.count else { return }
            let raw = row.values[dataIndex]
            guard raw != .null else { return }
            let old = GridDisplayOrderResolver.displayValue(
                raw, columnType: type, displayFormat: oldFormat, databaseType: databaseType
            )
            guard existing.selectedValues.contains(old) else { return }
            let new = GridDisplayOrderResolver.displayValue(
                raw, columnType: type, displayFormat: newFormat, databaseType: databaseType
            )
            if old != new {
                removed.insert(old)
                added.insert(new)
            }
        }
        var selected = existing.selectedValues
        selected.subtract(removed)
        selected.formUnion(added)
        guard selected != existing.selectedValues else { return nil }
        var filter = store.valueFilter
        filter.set(
            ColumnValueFilter(selectedValues: selected, includesNull: existing.includesNull),
            columnName: name,
            forColumn: dataIndex
        )
        return filter
    }

    func displayFormat(for column: DataGridColumn) -> ValueDisplayFormat? {
        let formats = store.displayFormats
        return column.dataIndex < formats.count ? formats[column.dataIndex] : nil
    }

    // MARK: - Editing

    func isColumnWritable(_ column: DataGridColumn) -> Bool {
        guard configuration.isEditable else { return false }
        let name = column.name
        if configuration.lockedColumns.contains(name) { return false }
        if configuration.traits.immutableColumns.contains(name) { return false }
        if changeState?.generatedColumns.contains(name) == true { return false }
        return true
    }

    var isEditing: Bool { mountedView?.isEditing ?? false }
    var holdsUnstagedDraft: Bool { mountedView?.holdsUnstagedDraft ?? false }
    var holdsRefusedDraft: Bool { mountedView?.holdsRefusedDraft ?? false }
    var holdsTransientUI: Bool { mountedView?.holdsTransientUI ?? false }
    var isTrackingInteraction: Bool { mountedView?.isTrackingInteraction ?? false }

    // Owners that deferred work while an editor was open resume here.
    var onEditingEnded: (@MainActor () -> Void)?

    func editingDidEnd() {
        onEditingEnded?()
    }

    @discardableResult
    func beginEditing(rowID: RowID, columnID: DataGridColumnID) -> Bool {
        guard let row = displayIndex(of: rowID), let column = columns.displayPosition(of: columnID) else { return false }
        return mountedView?.beginEditing(row: row, displayColumn: column) ?? false
    }

    // Owners call this before anything that repoints or replaces what an edit was made against.
    @discardableResult
    func commitEditing() -> Bool {
        mountedView?.commitEditing() ?? true
    }

    func discardEditing() {
        mountedView?.discardEditing()
    }

    @discardableResult
    func commit(_ edits: [DataGridCellEdit], actionName: String) -> Bool {
        commitOutcome(edits, actionName: actionName) == .committed
    }

    // Tells an edit that changes nothing from one the model or its owner refused, for a value window that closes on
    // the first and keeps its draft on the second.
    func commitOutcome(_ edits: [DataGridCellEdit], actionName: String) -> DataGridCommitOutcome {
        commitEach(edits, actionName: actionName).outcome
    }

    // Which edits were written and how many were refused, for a command that reports per cell, as Replace All does.
    func commitEach(
        _ edits: [DataGridCellEdit],
        actionName: String
    ) -> (outcome: DataGridCommitOutcome, written: IndexSet, refused: Int) {
        guard let actions else { return (.refused, [], edits.count) }
        let current = rows
        var resolved: [DataGridResolvedEdit] = []
        var written = IndexSet()
        var refused = 0
        for (index, edit) in edits.enumerated() {
            switch resolve(edit, in: current) {
            case .edit(let edit):
                resolved.append(edit)
                written.insert(index)
            case .unchanged:
                break
            case .refused:
                refused += 1
            }
        }
        guard !resolved.isEmpty else { return (refused > 0 ? .refused : .unchanged, [], refused) }
        guard actions.gridCommit(resolved, actionName: actionName) else { return (.refused, [], edits.count) }
        return (.committed, written, refused)
    }

    private enum Resolution {
        case edit(DataGridResolvedEdit)
        case unchanged
        case refused
    }

    private func resolve(_ edit: DataGridCellEdit, in rows: TableRows) -> Resolution {
        guard let column = columns.column(id: edit.columnID) ?? columnOutsidePresentation(edit.columnID, in: rows),
              isColumnWritable(column),
              let storageIndex = rows.index(of: edit.rowID) else { return .refused }
        guard let row = rows.materializedRow(at: storageIndex) else { return .refused }
        let dataIndex = column.dataIndex
        guard dataIndex < row.values.count, changeState?.isRowDeleted(edit.rowID) != true else { return .refused }
        guard rows.unloadedByteCount(row.id, column: dataIndex) == nil else { return .refused }

        let newValue: PluginCellValue
        let isExpression: Bool
        var removesField = false
        switch edit.value {
        case .enteredText(let text):
            if let text,
               let databaseType = configuration.traits.databaseType,
               let typed = CellEntry.typed(
                   text,
                   columnType: rows.editingColumnType(at: dataIndex),
                   databaseType: databaseType,
                   writer: configuration.traits.cellWriterSupport
               ) {
                newValue = typed.value
                isExpression = typed.isExpression
            } else if let entered = rows.enteredValue(text, forColumn: dataIndex) {
                newValue = entered
                isExpression = false
            } else {
                return .refused
            }
        case .value(let value, let expression):
            newValue = value
            isExpression = expression
        case .removeField:
            guard configuration.traits.supportsFieldRemoval else { return .refused }
            newValue = .null
            isExpression = false
            removesField = true
        }

        let oldValue = row.values[dataIndex]
        let absence = FieldAbsence(
            wasAbsent: rows.isAbsent(row.id, column: dataIndex),
            isAbsent: removesField,
            originalRow: rows.absentColumns(of: row.id)
        )
        let wasExpression = changeState?.isExpression(rowID: row.id, columnIndex: dataIndex) ?? false
        guard oldValue != newValue || absence.wasAbsent != absence.isAbsent || wasExpression != isExpression else {
            return .unchanged
        }
        return .edit(DataGridResolvedEdit(
            rowID: row.id,
            dataIndex: dataIndex,
            columnName: column.name,
            oldValue: oldValue,
            newValue: newValue,
            originalRow: Array(row.values),
            absence: absence,
            isExpression: isExpression
        ))
    }

    // An owner-built edit can target a column the user hid.
    private func columnOutsidePresentation(_ id: DataGridColumnID, in rows: TableRows) -> DataGridColumn? {
        let ids = DataGridColumnSet.columnIDs(for: rows.columns)
        guard let dataIndex = ids.firstIndex(of: id) else { return nil }
        return DataGridColumn(
            id: id,
            dataIndex: dataIndex,
            type: dataIndex < rows.columnTypes.count ? rows.columnTypes[dataIndex] : nil,
            comment: rows.columnComments[id.name]
        )
    }

    // MARK: - Mounting

    func attach(_ view: any DataGridMountedView) {
        mountedView = view
    }

    func detach(_ view: any DataGridMountedView) {
        guard mountedView === view else { return }
        mountedView = nil
    }

    var isMounted: Bool { mountedView != nil }

    func setFittingHeight(_ height: CGFloat) {
        guard height != fittingHeight else { return }
        fittingHeight = height
    }

    func revealColumn(_ id: DataGridColumnID) {
        guard let position = columns.displayPosition(of: id) else { return }
        mountedView?.revealColumn(position)
    }

    func viewportSample() -> (row: Int, offset: CGFloat)? {
        mountedView?.viewportSample()
    }

    // A pending-change mark or a tint changed with no value under it.
    func repaintRows(_ rowIDs: some Sequence<RowID>) {
        guard let mountedView else { return }
        let indexes = order.displayIndexes(of: rowIDs, in: rows)
        guard !indexes.isEmpty else { return }
        mountedView.apply(.rowsUpdated(indexes, columns: nil))
    }

    // A column's summary rule moved with no value under it, so only the selection summary is computed again.
    func summaryRulesDidChange() {
        mountedView?.summaryRulesDidChange()
    }

    func repaintAllRows() {
        guard let mountedView, rowCount > 0 else { return }
        mountedView.apply(.allRowsRepainted)
    }

    func anchor(for column: DataGridColumn) -> (view: NSView, rect: NSRect)? {
        guard let position = columns.displayPosition(of: column.id) else { return nil }
        return mountedView?.anchor(forColumn: position)
    }

    func reveal(rowID: RowID, columnID: DataGridColumnID? = nil) {
        guard let row = displayIndex(of: rowID) else { return }
        mountedView?.reveal(row: row, displayColumn: columnID.flatMap { columns.displayPosition(of: $0) })
    }

    @discardableResult
    func focus() -> Bool {
        mountedView?.focus() ?? false
    }
}
