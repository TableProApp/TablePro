//
//  CompareVisibility.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// What the two sides' visibility leaves of a comparison: nothing is dropped, created or changed on a guess.
internal struct CompareVisibility: Sendable, Equatable {
    internal var source = CatalogVisibility.whole
    internal var target = CatalogVisibility.whole

    internal static let partOfSourceTable = String(
        localized: "The source's login may not see all of this table, so it's left as it is."
    )
    internal static let partOfTargetTable = String(
        localized: "The target's login may not see all of this table, so it's left as it is."
    )

    internal func sourceRead(_ read: TableStructureRead) -> TableStructureRead {
        source.showsOnlyPart(of: read.table.name) ? read.failing(Self.partOfSourceTable) : read
    }

    internal func targetRead(_ read: TableStructureRead) -> TableStructureRead {
        target.showsOnlyPart(of: read.table.name) ? read.failing(Self.partOfTargetTable) : read
    }

    internal func settling(_ result: CompareObjectResult) -> CompareObjectResult {
        guard result.isComparable, result.scriptRefusal == nil, let refusal = refusal(for: result) else { return result }
        return result.refusingScript(refusal)
    }

    private func refusal(for result: CompareObjectResult) -> String? {
        let kind = result.identity.kind
        switch result.status {
        case .onlyInTarget where source.extent(of: kind) != .whole:
            return kind == .table
                ? String(localized: "The source's login may not see every table. This one may be there too, so the script doesn't drop it.")
                : String(localized: "The source's login may not see every object of this kind. This one may be there too, so the script doesn't drop it.")
        case .onlyInSource where target.extent(of: kind) == .partial:
            return kind == .table
                ? String(localized: "The target's login may not see every table. This one may be there already, so the script doesn't create it.")
                : String(localized: "The target's login may not see every object of this kind. This one may be there already, so the script doesn't create it.")
        case .differs where kind == .table && source.partlyShown == .unknown && result.changes.contains(where: \.removes):
            return Self.partOfSourceTable
        default:
            return nil
        }
    }
}

private extension SchemaChange {
    var removes: Bool {
        if case .modifyPrimaryKey = self { return true }
        return isDelete
    }
}

internal extension TableStructureRead {
    func failing(_ reason: String) -> TableStructureRead {
        guard failure == nil else { return self }
        return TableStructureRead(
            table: table, columns: columns, indexes: indexes, foreignKeys: foreignKeys,
            metadata: metadata, failure: reason, objectIndexes: objectIndexes
        )
    }
}
