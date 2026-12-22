import Foundation
import TableProConnectionLibrary
import TableProModels

nonisolated extension DatabaseConnection {
    // `==` reads two spellings of é in a file path, which can be two files, as one, so a record that changed only so
    // would read as unchanged. The database file and the access given to it are in the first two; the tunnel's keys
    // and the TLS files are in `namedFiles`.
    func isSameRecord(as other: DatabaseConnection) -> Bool {
        self == other
            && StoredFilePath.sameText(database, other.database)
            && StoredFilePath.sameText(additionalFields, other.additionalFields)
            && StoredFilePath.sameText(namedFiles, other.namedFiles)
    }

    private var namedFiles: [String?] {
        var files: [String?] = [
            sshConfiguration?.privateKeyPath,
            sshConfiguration?.macAgentSocketPath,
            sshConfiguration?.macRemoteFilePath
        ]
        files += (sshConfiguration?.jumpHosts ?? []).map(\.macPrivateKeyPath)
        files += [
            sslConfiguration?.caCertificatePath,
            sslConfiguration?.clientCertificatePath,
            sslConfiguration?.clientKeyPath
        ]
        return files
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
