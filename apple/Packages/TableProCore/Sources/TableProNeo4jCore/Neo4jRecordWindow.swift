import Foundation

// The part of PluginKit's read budget a window needs, so this module stays free of PluginKit.
public protocol Neo4jReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

// A PULL asks for at most one record past the cap, which tells a cut result from one that ended at the cap.
public struct Neo4jRecordWindow<Budget: Neo4jReadBudget>: Sendable {
    private let rowCap: Int?
    private let pageCeiling: Int
    private let browseKind: Neo4jEntityKind?
    private var budget: Budget
    public private(set) var records: [[PackStreamValue]] = []
    public private(set) var isFull = false

    public init(rowCap: Int?, pageCeiling: Int, browseKind: Neo4jEntityKind?, budget: Budget) {
        self.rowCap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        self.pageCeiling = max(1, pageCeiling)
        self.browseKind = browseKind
        self.budget = budget
    }

    public var nextPull: Int64 {
        let left = rowCap.map { $0 + 1 - records.count } ?? pageCeiling
        return Int64(budget.nextPageSize(maximum: min(left, pageCeiling)))
    }

    public mutating func append(_ batch: [[PackStreamValue]], keys: [String]) {
        let spreading = keys.count == 1 ? browseKind : nil
        for record in batch {
            guard !isFull else { return }
            if let rowCap, records.count >= rowCap {
                isFull = true
                return
            }
            records.append(record)
            budget.keep(rowOfBytes: Neo4jResultTable.cellBytes(of: record, keys: keys, spreading: spreading))
            isFull = budget.isSpent
        }
    }
}
