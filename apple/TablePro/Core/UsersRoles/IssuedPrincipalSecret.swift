import Foundation
import TableProPluginKit

// Held in memory until its sheet closes. It prints as a placeholder, so no log line or dump of a value that holds it
// can carry the secret.
struct IssuedPrincipalSecret: Identifiable, Sendable {
    let id = UUID()
    let principal: PluginPrincipalRef
    let value: String
}

extension IssuedPrincipalSecret: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    var description: String { "IssuedPrincipalSecret(<redacted>)" }
    var debugDescription: String { description }
    var customMirror: Mirror { Mirror(self, children: []) }
}
