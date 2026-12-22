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

    // `==` reads two spellings of é as one, so picking the other one of a file would leave the draft as it was.
    func isSameDraft(as other: ConnectionDraft) -> Bool {
        self == other
            && StoredFilePath.sameText(database, other.database)
            && StoredFilePath.sameText(fieldValues, other.fieldValues)
    }

    // Every edit ends here, so picking, typing or pasting another file turns the setting off in the same step.
    mutating func settleFileBoundGrant() {
        guard let grant = fileBoundGrant else { return }
        fieldValues = grant.settled(fieldValues, for: openedFile(of: grant))
    }
}
