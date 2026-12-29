import Foundation
import TableProModels
import TableProMSSQLCore
import TableProPluginKit

extension ConnectionFormViewModel {
    // Only the Mac sets this up. The form shows what a synced connection signs in with.
    var entraSignIn: EntraSignInMethod? {
        guard type == .mssql, let existingConnection, existingConnection.type == .mssql,
              MSSQLConnectionOptions.authMethod(from: existingConnection.additionalFields) == .entra
        else { return nil }
        return EntraSignInMethod(fields: existingConnection.additionalFields)
    }
}
