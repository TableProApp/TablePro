import Foundation
import TableProDatabase
import TableProModels

nonisolated enum TableBrowseMode: Equatable, Sendable {
    case sql
    case keyContents

    // A lost session leaves no driver to ask, and the screen keeps the shape it had.
    init(driver: (any DatabaseDriver)?, databaseType: DatabaseType) {
        guard let driver else {
            self = databaseType == .redis ? .keyContents : .sql
            return
        }
        self = Self.keyContentsReader(of: driver) == nil ? .sql : .keyContents
    }

    static func keyContentsReader(of driver: (any DatabaseDriver)?) -> (any KeyContentsBrowsing)? {
        driver as? any KeyContentsBrowsing
    }
}
