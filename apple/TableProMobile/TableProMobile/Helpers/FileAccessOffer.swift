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

    // A connection that names another file by now stays as it is.
    func turnOn(in connection: inout DatabaseConnection) {
        guard connection.type == .duckdb, connection.duckDBFile == file else { return }
        connection.additionalFields = FileBoundGrant.duckDBFileAccess.setting(
            true, for: file, in: connection.additionalFields
        )
    }
}
