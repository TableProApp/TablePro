//
//  StagedObjectOperation.swift
//  TablePro
//

import Foundation

// A sidebar change to an object that is not a table's rows: it waits for Save like a staged Drop Table (D-22).
enum StagedObjectOperation: Equatable, Identifiable {
    case dropContainer(DatabaseContainerRef, dropsDependentObjects: Bool)
    case dropType(DatabaseTreeUserTypeRef, cascade: Bool)
    case setComment(DatabaseObjectTarget, comment: String?)

    // One entry per object and intent: staging the same change again replaces the older choice.
    var id: String {
        switch self {
        case .dropContainer(let ref, _):
            "drop\u{1}\(ref.id)"
        case .dropType(let ref, _):
            "dropType\u{1}\(ref.id)"
        case .setComment(let target, _):
            IdentityPath.joined(
                ["comment", target.scope.database, target.schema ?? "", target.name],
                separator: "\u{1}"
            )
        }
    }

    var summary: String {
        switch self {
        case .dropContainer(let ref, _):
            String(format: String(localized: "drop %@"), ref.name)
        case .dropType(let ref, _):
            String(format: String(localized: "drop %@"), ref.type.name)
        case .setComment(let target, _):
            String(format: String(localized: "comment on %@"), target.name)
        }
    }

    var isDrop: Bool {
        if case .setComment = self { return false }
        return true
    }
}

// Each staging is its own entry, so a Save runs only what was staged before it was pressed, even when the same
// choice is discarded and staged again while that Save runs.
struct StagedObjectEntry: Equatable, Identifiable {
    let id: UUID
    let operation: StagedObjectOperation
}

extension Array where Element == StagedObjectEntry {
    var operations: [StagedObjectOperation] { map(\.operation) }

    mutating func stage(_ operation: StagedObjectOperation) {
        removeAll { $0.operation.id == operation.id }
        append(StagedObjectEntry(id: UUID(), operation: operation))
    }
}
