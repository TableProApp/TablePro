import Foundation
import TableProPluginKit
import TableProWireIO

/// The items of a read, in the order the result shows them.
///
/// Sort terms DynamoDB could not apply are applied here, and only to a result held in full: the first page of a
/// sorted table is not the first page re-ordered. Under a byte limit neither order keeps an item past the one that
/// crosses it, so a sorted read of a large table holds what it returns and not the table.
struct DynamoDBReadRows {
    struct Shown {
        let items: [DynamoDBItem]
        let isTruncated: Bool
        let note: String?
    }

    private let terms: [DynamoDBOrderTerm]
    private let wanted: Int
    private var count = 0
    private var items: [DynamoDBItem] = []
    private var budget: PluginReadBudget?
    private var sorted: LeadingRows<DynamoDBItem>?

    // `byteLimit` is for a sorted read alone; the reader of an unsorted one stops at it.
    init(sortedBy terms: [DynamoDBOrderTerm], wanted: Int, byteLimit: Int?) {
        self.terms = terms
        self.wanted = max(wanted, 0)
        guard !terms.isEmpty, let byteLimit else { return }
        budget = PluginReadBudget(byteLimit: byteLimit)
        sorted = LeadingRows(
            maximumRows: self.wanted,
            maximumBytes: byteLimit,
            precedes: { DynamoDBItemTable.precedes($0, $1, by: terms) },
            rowBytes: { item in
                DynamoDBPluginDriver.gridCells(of: item).reduce(0) { total, cell in
                    switch cell {
                    case .null: total
                    case .text(let text): total + text.utf8.count
                    case .bytes(let data): total + data.count
                    }
                }
            }
        )
    }

    mutating func add(_ item: DynamoDBItem) {
        count += 1
        sorted?.add(item)
        guard budget?.isSpent != true else { return }
        items.append(item)
        budget?.keep(DynamoDBPluginDriver.gridCells(of: item))
    }

    mutating func shown(isComplete: Bool) -> Shown {
        guard !terms.isEmpty else {
            return Shown(items: Array(items.prefix(wanted)), isTruncated: count > wanted, note: nil)
        }
        guard isComplete else {
            let names = terms.map(\.attribute).joined(separator: ", ")
            return Shown(
                items: Array(items.prefix(wanted)),
                isTruncated: count > wanted || items.count < count,
                note: String(format: String(
                    localized: "In DynamoDB order: sorting by %@ needs the whole result, or a Query on that sort key"
                ), names)
            )
        }
        if let leading = sorted?.finish() {
            return Shown(items: leading.rows, isTruncated: leading.isCut, note: nil)
        }
        let all = DynamoDBItemTable.sorted(items, by: terms)
        return Shown(items: Array(all.prefix(wanted)), isTruncated: count > wanted, note: nil)
    }
}
