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
    // Not while a mutation runs: the scan's activity would replace the mutation's and unlock editing under it.
    func showRaggedRows() {
        guard let table, shownRowKeys == nil, !isBusy else { return }
        let activityID = beginActivity(title: String(localized: "Finding Rows…"), isMutation: false)
        let reporter = progressReporter(for: activityID)
        let revision = installRevision
        setQueryTask(Task { [weak self] in
            do {
                let keys = try await TabularRaggedRows.keys(in: table, progress: reporter)
                guard let self else { return }
                self.endActivity(activityID)
                // A mutation started during the scan owns the window until it ends; the rows are found again later.
                guard !Task.isCancelled, !self.isBusy, self.installRevision == revision,
                      self.table?.generation == table.generation else { return }
                self.shownRowKeys = Set(keys)
                self.runQuery()
            } catch {
                self?.endActivity(activityID)
            }
        })
    }

    func showAllRows() {
        guard shownRowKeys != nil, !isBusy else { return }
        shownRowKeys = nil
        runQuery()
    }

    // The first values of each column as the commands read them: the text, and whether the cell is null, which Split
    // reads as empty while Merge reads the text.
    func samples(of columns: [TabularColumnID], limit: Int) -> [[DataFileColumnSample]] {
        guard let table, limit > 0 else { return [] }
        let keys = Array(visibleKeys().prefix(limit))
        var rowsByKey: [Int: [DataFileColumnSample]] = [:]
        table.scan(columns: columns, keys: keys) { key, cells in
            rowsByKey[key] = (0..<cells.count).map {
                DataFileColumnSample(text: cells.string(at: $0), isNull: cells.kinds[$0].isNullLike)
            }
            return true
        }
        return keys.compactMap { rowsByKey[$0] }
    }

    func sampleValues(of columns: [TabularColumnID], limit: Int) -> [[String]] {
        samples(of: columns, limit: limit).map { row in row.map { $0.isNull ? "" : $0.text } }
    }
}
