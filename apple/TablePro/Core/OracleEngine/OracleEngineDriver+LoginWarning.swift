import Foundation
import TableProFFI
import TableProPluginKit

nonisolated extension OracleEngineDriver {
    var connectionWarning: String? { engine.flatMap { Self.warning(for: $0.warnings()) } }

    static func warning(for warnings: [ConnectionWarningTag]) -> String? {
        for case .passwordExpires(let days) in warnings {
            guard let days else {
                return String(localized: "This account's password has expired. Change it while the server still lets you sign in.")
            }
            return String(
                format: String(localized: "This account's password expires soon. Days left: %lld."), Int64(days)
            )
        }
        return nil
    }
}
