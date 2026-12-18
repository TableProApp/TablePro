//
//  ColumnReorderSupport.swift
//  TablePro
//

import Foundation

// Curated per type so the drag is offered before connecting; `StructureServerSupport` carries a release's refusal.
enum ColumnReorderSupport: Sendable, Equatable {
    // Positional DDL, no row read or written: `MODIFY COLUMN ... FIRST | AFTER`, or Oracle's invisible/visible cycle.
    case alter

    // The table is recreated and its rows copied, after the script is reviewed and confirmed.
    case rebuild

    case unsupported
}

enum ColumnReorderAvailability: Sendable, Equatable {
    case available(ColumnReorderSupport)

    // A list with no order to change, such as indexes, so nothing is explained.
    case notApplicable

    // Withheld where a drag is expected, so the reason is shown.
    case unavailable(reason: String)

    var support: ColumnReorderSupport? {
        if case .available(let support) = self { return support }
        return nil
    }

    var isAvailable: Bool { support != nil }

    var unavailableReason: String? {
        if case .unavailable(let reason) = self { return reason }
        return nil
    }
}

// NSTableView's drop index counts the moved row in its old place, so one row down is a drop two rows on.
enum ColumnMove {
    enum Direction {
        case up
        case down
    }

    static func dropIndex(movingRow row: Int, _ direction: Direction) -> Int {
        switch direction {
        case .up: return row - 1
        case .down: return row + 2
        }
    }

    static func isPossible(movingRow row: Int, _ direction: Direction, columnCount: Int) -> Bool {
        switch direction {
        case .up: return row > 0 && row < columnCount
        case .down: return row >= 0 && row < columnCount - 1
        }
    }
}

// The drag and its explanation come from one place: splitting them let 30 engines take a drop that did nothing.
enum ColumnReorderPolicy {
    // `kindRefusal` is the object kind's (#2726), `serverRefusal` the connected driver's `.reorderColumns` refusal.
    static func resolve(
        support: ColumnReorderSupport,
        engineName: String,
        isColumnsTab: Bool,
        kindRefusal: String?,
        serverRefusal: String?,
        canEditSchema: Bool,
        hasStagedChanges: Bool,
        isRearranged: Bool
    ) -> ColumnReorderAvailability {
        guard isColumnsTab else { return .notApplicable }
        // Every mechanism emits table DDL, so a drag on anything else would end in an error.
        if let kindRefusal {
            return .unavailable(reason: kindRefusal)
        }
        guard canEditSchema else {
            return .unavailable(
                reason: String(format: String(localized: "%@ cannot edit a table's structure."), engineName)
            )
        }
        switch support {
        case .unsupported:
            return .unavailable(
                reason: String(
                    format: String(localized: "%@ cannot change the order of a table's columns."),
                    engineName
                )
            )
        case .alter, .rebuild:
            if let serverRefusal {
                return .unavailable(reason: serverRefusal)
            }
            guard !hasStagedChanges else {
                return .unavailable(
                    reason: String(localized: "Save or discard the pending structure changes before reordering columns.")
                )
            }
            // A drop names a position on screen, which a filtered or sorted list cannot map back to the table's order.
            guard !isRearranged else {
                return .unavailable(
                    reason: String(localized: "Clear the filter and the sort to reorder columns.")
                )
            }
            return .available(support)
        }
    }
}
