//
//  ConnectionDraft+FileBoundGrant.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

extension ConnectionDraft {
    var fileBoundGrant: FileBoundGrant? { FileBoundGrant.of(typeId: type.rawValue) }

    func openedFile(of grant: FileBoundGrant) -> String? {
        grant.openedFile(database: database, fields: fieldValues)
    }

    // Every edit ends here, so picking, typing or pasting another file turns the setting off in the same step.
    mutating func settleFileBoundGrant() {
        guard let grant = fileBoundGrant else { return }
        fieldValues = grant.settled(fieldValues, for: openedFile(of: grant))
    }
}
