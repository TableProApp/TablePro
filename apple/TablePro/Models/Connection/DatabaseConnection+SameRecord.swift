//
//  DatabaseConnection+SameRecord.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

extension DatabaseConnection {
    // `==` reads two spellings of é in a file path, which can be two files, as one, so a record that changed only so
    // would read as unchanged. Every file and the access given to it are in these two.
    func isSameRecord(as other: DatabaseConnection) -> Bool {
        self == other
            && StoredFilePath.sameText(database, other.database)
            && StoredFilePath.sameText(additionalFields, other.additionalFields)
    }
}
