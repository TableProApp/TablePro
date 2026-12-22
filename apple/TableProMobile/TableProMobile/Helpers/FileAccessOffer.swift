import Foundation
import TableProConnectionLibrary
import TableProModels
import TableProPluginKit

// What a failure says would have let the run through: access to other files, given to the file the session has open.
nonisolated struct FileAccessOffer: Equatable, Sendable {
    let file: String

    var fileName: String { (file as NSString).lastPathComponent }

    init?(_ error: (any Error)?, openedBy connection: DatabaseConnection) {
        guard let fieldId = (error as? any PluginDriverError)?.enablingConnectionFieldId,
              fieldId == FileBoundGrant.duckDBFileAccess.fieldId,
              connection.type == .duckdb,
              let file = connection.duckDBFile
        else { return nil }
        self.file = file
    }

    // By bytes: a connection that names the other spelling of é by now opens another file. The spelling the session
    // opened is that file, even one `namesSameFile` cannot place.
    func isForFile(of connection: DatabaseConnection) -> Bool {
        guard connection.type == .duckdb, let opened = connection.duckDBFile else { return false }
        return StoredFilePath.sameText(opened, file) || StoredFilePath.namesSameFile(opened, file)
    }

    // Given in the connection's own spelling of the path, the one the grant is read against at the next open.
    func turnOn(in connection: inout DatabaseConnection) {
        guard isForFile(of: connection), let opened = connection.duckDBFile else { return }
        connection.additionalFields = FileBoundGrant.duckDBFileAccess.setting(
            true, for: opened, in: connection.additionalFields
        )
    }
}
