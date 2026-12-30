import Foundation
import TableProModels
import TableProMSSQLCore
import TableProPluginKit

extension ConnectionFormViewModel {
    // Only the Mac sets this up. The form shows what a synced connection signs in with.
    var entraSignIn: EntraSignInMethod? {
        type == .mssql ? existingEntraSignIn : nil
    }

    func takesToken(as type: DatabaseType) -> Bool {
        type == .mssql && existingEntraSignIn == .token
    }

    // A record saved as another engine since still holds these fields, and the driver reads them once it is SQL Server.
    private var existingEntraSignIn: EntraSignInMethod? {
        guard let existingConnection,
              MSSQLConnectionOptions.authMethod(from: existingConnection.additionalFields) == .entra
        else { return nil }
        return EntraSignInMethod(fields: existingConnection.additionalFields)
    }
}
