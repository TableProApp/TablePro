import Foundation

struct DataGridRowOrder: Equatable {
    private(set) var filteredIDs: [RowID]?
    private var displayIndexByID: [RowID: Int]?
    private(set) var revision: Int

    static let unfiltered = DataGridRowOrder(filteredIDs: nil, revision: 0)

    init(filteredIDs: [RowID]?, revision: Int) {
        self.filteredIDs = filteredIDs
        self.revision = revision
        if let filteredIDs {
            var index: [RowID: Int] = [:]
            index.reserveCapacity(filteredIDs.count)
            for (position, id) in filteredIDs.enumerated() {
                index[id] = position
            }
            displayIndexByID = index
        } else {
            displayIndexByID = nil
        }
    }

    var isFiltered: Bool { filteredIDs != nil }

    func count(in tableRows: TableRows) -> Int {
        filteredIDs?.count ?? tableRows.count
    }

    func rowID(at displayIndex: Int, in tableRows: TableRows) -> RowID? {
        if let filteredIDs {
            guard displayIndex >= 0, displayIndex < filteredIDs.count else { return nil }
            return filteredIDs[displayIndex]
        }
        return tableRows.rowID(at: displayIndex)
    }

    func storageIndex(at displayIndex: Int, in tableRows: TableRows) -> Int? {
        guard let id = rowID(at: displayIndex, in: tableRows) else { return nil }
        return tableRows.index(of: id)
    }

    func row(at displayIndex: Int, in tableRows: TableRows) -> Row? {
        storageIndex(at: displayIndex, in: tableRows).flatMap { tableRows.materializedRow(at: $0) }
    }

    func displayIndex(of id: RowID, in tableRows: TableRows) -> Int? {
        if let displayIndexByID {
            return displayIndexByID[id]
        }
        return tableRows.index(of: id)
    }

    func displayIndex(ofStorageIndex storageIndex: Int, in tableRows: TableRows) -> Int? {
        guard let id = tableRows.rowID(at: storageIndex) else { return nil }
        guard isFiltered else { return storageIndex }
        return displayIndex(of: id, in: tableRows)
    }

    func rowIDs(atDisplayIndexes indexes: IndexSet, in tableRows: TableRows) -> [RowID] {
        indexes.compactMap { rowID(at: $0, in: tableRows) }
    }

    // Walks the rows without copying them: a Row holds four references, and a selection step reads a million ids.
    func rowIDRuns(atDisplayIndexes indexes: IndexSet, in tableRows: TableRows) -> RowIDRuns {
        var runs = RowIDRuns()
        if let filteredIDs {
            for range in indexes.rangeView {
                for index in range.clamped(to: 0..<filteredIDs.count) {
                    runs.append(filteredIDs[index])
                }
            }
            return runs
        }
        tableRows.rows.withUnsafeBufferPointer { rows in
            for range in indexes.rangeView {
                runs.append(rowsIn: UnsafeBufferPointer(rebasing: rows[range.clamped(to: 0..<rows.count)]))
            }
        }
        return runs
    }

    func displayIndexes(of ids: some Sequence<RowID>, in tableRows: TableRows) -> IndexSet {
        IndexSet(ids.compactMap { displayIndex(of: $0, in: tableRows) })
    }

    // Resolves runs to display positions at run granularity: an unfiltered result still in arrival order
    // maps each `.existing` run to one display range, so Select All on a million rows is a range insert
    // rather than a million lookups. A sorted buffer or a filtered order has no such shortcut and falls
    // back to the per-id path.
    func displayIndexes(ofRuns rowRuns: RowIDRuns, in tableRows: TableRows) -> IndexSet {
        guard !isFiltered, let base = tableRows.contiguousExistingBase else {
            return displayIndexes(of: rowRuns, in: tableRows)
        }
        let count = tableRows.count
        var set = IndexSet()
        rowRuns.forEachSegment { segment in
            // In a contiguous run there are no inserted rows, and identities outside it were removed.
            guard case .existing(let identities) = segment else { return }
            let lower = max(identities.lowerBound - base, 0)
            let upper = min(identities.upperBound - base, count)
            if lower < upper { set.insert(integersIn: lower..<upper) }
        }
        return set
    }
}
