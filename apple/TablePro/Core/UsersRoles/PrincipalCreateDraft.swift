import Foundation
import TableProPluginKit

// What New User or New Role holds until it is staged.
struct PrincipalCreateDraft {
    static let anyHost = "%"

    var name = ""
    var host = PrincipalCreateDraft.anyHost
    var password = ""
    var isRole = false

    func takesPassword(for capabilities: UsersRolesViewModel.Capabilities) -> Bool {
        !isRole && capabilities.password
    }

    func isComplete(for capabilities: UsersRolesViewModel.Capabilities) -> Bool {
        !Self.trimmed(name).isEmpty && capabilities.issuedSecretIsShown && (!takesPassword(for: capabilities) || !password.isEmpty)
    }

    func definition(for capabilities: UsersRolesViewModel.Capabilities) -> PluginPrincipalDefinition {
        // MySQL and MariaDB store a host in lower case, so the staged account is spelled as the server will list it.
        let typedHost = Self.trimmed(host).lowercased()
        return PluginPrincipalDefinition(
            ref: PluginPrincipalRef(
                name: Self.trimmed(name),
                // The field's prompt is `%`, so an empty one means any host.
                host: capabilities.hostScoping ? (typedHost.isEmpty ? Self.anyHost : typedHost) : nil
            ),
            password: takesPassword(for: capabilities) && !password.isEmpty ? password : nil,
            canLogin: !isRole
        )
    }

    private static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
