//
//  RowPositions.swift
//  TablePro
//

import Foundation

// Where each row id sits. A result's rows arrive as `.existing(n)` in order, so that run is two integers; only the
// rows outside it are hashed.
struct RowPositions: Sendable {
    private var runStart = 0
    private var runCount = 0
    private var others: [RowID: Int] = [:]

    init() {}

    init(of rows: ContiguousArray<Row>) {
        for (position, row) in rows.enumerated() {
            append(row.id, at: position)
        }
    }

    // The rows a lookup has to hash, which is none for a result read in order.
    var hashedCount: Int { others.count }

    // When the whole buffer is one contiguous `.existing` run (a result read in order, never sorted,
    // trimmed or inserted into), `.existing(k)` sits at `k - runStart`. nil otherwise, so the caller
    // falls back to a per-id lookup. `count` is the buffer's row count.
    func contiguousRunBase(count: Int) -> Int? {
        others.isEmpty && runCount == count ? runStart : nil
    }

    // A repeated id resolves to its last position: every position after the run is in `others`.
    subscript(id: RowID) -> Int? {
        if let position = others[id] { return position }
        guard case .existing(let key) = id else { return nil }
        let (position, overflow) = key.subtractingReportingOverflow(runStart)
        guard !overflow, position >= 0, position < runCount else { return nil }
        return position
    }

    mutating func append(_ id: RowID, at position: Int) {
        if others.isEmpty, position == runCount, case .existing(let key) = id,
           runCount == 0 || key == runStart &+ runCount {
            if runCount == 0 { runStart = key }
            runCount += 1
        } else {
            others[id] = position
        }
    }

    // For rows inserted, removed or moved at `position` or after it.
    mutating func reindex(from position: Int, in rows: ContiguousArray<Row>) {
        let start = max(position, 0)
        runCount = min(runCount, start)
        if !others.isEmpty {
            others = others.filter { $0.value < start }
        }
        for index in stride(from: start, to: rows.count, by: 1) {
            append(rows[index].id, at: index)
        }
    }
}

// Which store row holds each `.existing` id's original value. The store is append-only, so an id's store index never
// shifts: a page arrives as a contiguous `.existing` run mapped to a contiguous store range, kept as three ints, and a
// removal only drops the id. Inserted rows carry their value in the overlay, not the store, so they never land here.
struct StoreIndexMap: Sendable {
    private struct Run: Sendable {
        var existingStart: Int
        var storeBase: Int
        var count: Int
    }

    private var runs: [Run] = []
    private var removed: Set<RowID> = []

    init() {}

    // The ids a lookup has to hash, which is none until a row is removed.
    var hashedCount: Int { removed.count }

    subscript(id: RowID) -> Int? {
        guard case .existing(let key) = id, !removed.contains(id) else { return nil }
        for run in runs {
            let offset = key - run.existingStart
            if offset >= 0, offset < run.count { return run.storeBase + offset }
        }
        return nil
    }

    mutating func append(_ id: RowID, storeIndex: Int) {
        guard case .existing(let key) = id else { return }
        removed.remove(id)
        if var last = runs.last, key == last.existingStart + last.count, storeIndex == last.storeBase + last.count {
            last.count += 1
            runs[runs.count - 1] = last
        } else {
            runs.append(Run(existingStart: key, storeBase: storeIndex, count: 1))
        }
    }

    mutating func removeValue(forKey id: RowID) {
        removed.insert(id)
    }
}
