import Foundation
import TableProModels
import TableProMSSQLCore
import TableProPluginKit

nonisolated extension UnreadableTextTally {
    convenience init(databaseType: DatabaseType) {
        guard databaseType == .mssql else {
            self.init(holdsUnreadableText: nil)
            return
        }
        self.init(holdsUnreadableText: { value in
            value.asText.map { UnreadableTextTally.isUnreadable($0, databaseType: databaseType) } ?? false
        })
    }

    static func isUnreadable(_ text: String, databaseType: DatabaseType) -> Bool {
        databaseType == .mssql && !MSSQLRowMatch.identifiesRow(text)
    }
}
