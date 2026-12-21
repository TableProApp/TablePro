//
//  DatabaseConnection+FileBoundGrant.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

extension DatabaseConnection {
    var fileBoundGrant: FileBoundGrant? { FileBoundGrant.of(typeId: type.rawValue) }

    func openedFile(of grant: FileBoundGrant) -> String? {
        grant.openedFile(database: database, fields: additionalFields)
    }

    mutating func settleFileBoundGrant() {
        guard let grant = fileBoundGrant else { return }
        additionalFields = grant.settled(additionalFields, for: openedFile(of: grant))
    }

    mutating func removeOtherTypesGrantedFiles() {
        for other in FileBoundGrant.all where other.typeId != type.rawValue {
            additionalFields[other.pathFieldId] = nil
        }
    }
}
