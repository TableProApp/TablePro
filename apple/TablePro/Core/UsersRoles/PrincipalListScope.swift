import Foundation
import TableProPluginKit

// Where a list of users and roles was read. SQL Server lists the database's users, PostgreSQL grants on the database's
// objects without naming it, and Oracle drops a container's local role, so a list read in one says nothing about
// another.
struct PrincipalListScope: Equatable, Sendable {
    // Nil where the principals belong to the server.
    let database: String?

    static func == (lhs: PrincipalListScope, rhs: PrincipalListScope) -> Bool {
        CatalogName.same(lhs.database, rhs.database)
    }

    static func read(on driver: any PluginPrincipalManagement) async throws -> PrincipalListScope {
        PrincipalListScope(database: try await driver.principalDatabase())
    }

    func verify(on driver: any PluginPrincipalManagement) async throws {
        let found = try await Self.read(on: driver)
        guard found == self else { throw PrincipalDatabaseMovedError(listed: database, found: found.database) }
    }
}

struct PrincipalDatabaseMovedError: LocalizedError {
    let listed: String?
    let found: String?

    var errorDescription: String? {
        String(
            format: String(
                localized: """
                    These users and roles were read in %1$@, and the connection is now in %2$@. Nothing was read or \
                    changed. Switch back to %1$@, or refresh to work in %2$@.
                    """
            ),
            listed ?? "",
            found ?? ""
        )
    }

    // A refresh read the list again in the new place, so what was staged in the old one went with the old list.
    var discardedWorkDescription: String {
        String(
            format: String(
                localized: """
                    The connection moved from %1$@ to %2$@, so the users and roles were read again in %2$@. The \
                    changes staged in %1$@ were cleared.
                    """
            ),
            listed ?? "",
            found ?? ""
        )
    }
}
