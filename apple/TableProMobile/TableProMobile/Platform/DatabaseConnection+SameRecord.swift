import Foundation
import TableProConnectionLibrary
import TableProModels

nonisolated extension DatabaseConnection {
    // `==` reads two spellings of é in a file path, which can be two files, as one, so a record that changed only so
    // would read as unchanged. Every file and the access given to it are in these two.
    func isSameRecord(as other: DatabaseConnection) -> Bool {
        self == other
            && StoredFilePath.sameText(database, other.database)
            && StoredFilePath.sameText(additionalFields, other.additionalFields)
    }
}

nonisolated extension [DatabaseConnection] {
    func isSameRecords(as other: [DatabaseConnection]) -> Bool {
        count == other.count && zip(self, other).allSatisfy { $0.isSameRecord(as: $1) }
    }
}

// SwiftUI's onChange compares with `==`, which would let a file picked in its other spelling of é pass unnoticed.
nonisolated struct ConnectionRecords: Equatable {
    let records: [DatabaseConnection]

    static func == (lhs: ConnectionRecords, rhs: ConnectionRecords) -> Bool {
        lhs.records.isSameRecords(as: rhs.records)
    }
}
