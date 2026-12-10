//
//  DataFileController+RaggedRows.swift
//  TablePro
//

import Foundation
import TableProTabular
import TableProTabularIO

extension DataFileController {
    var isShowingRaggedRows: Bool {
        shownRowKeys != nil
    }

    // Narrows the grid to the rows with a different field count; the filter and the sort still apply on top.
    func showRaggedRows() {
        guard let table, shownRowKeys == nil else { return }
        let activityID = beginActivity(title: String(localized: "Finding Rows…"), isMutation: false)
        let reporter = progressReporter(for: activityID)
        setQueryTask(Task { [weak self] in
            do {
                let keys = try await TabularRaggedRows.keys(in: table, progress: reporter)
                guard let self else { return }
                self.endActivity(activityID)
                guard self.table?.generation == table.generation else { return }
                self.shownRowKeys = Set(keys)
                self.runQuery()
            } catch {
                self?.endActivity(activityID)
            }
        })
    }

    func showAllRows() {
        guard shownRowKeys != nil else { return }
        shownRowKeys = nil
        runQuery()
    }

    // The first values of each column, for a sheet's preview of what a command will make of them.
    func sampleValues(of columns: [TabularColumnID], limit: Int) -> [[String]] {
        guard let table, limit > 0 else { return [] }
        let keys = Array(visibleKeys().prefix(limit))
        var rowsByKey: [Int: [String]] = [:]
        table.scan(columns: columns, keys: keys) { key, cells in
            rowsByKey[key] = (0..<cells.count).map { cells.kinds[$0].isNullLike ? "" : cells.string(at: $0) }
            return true
        }
        return keys.compactMap { rowsByKey[$0] }
    }
}
