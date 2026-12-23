import Foundation
import TableProFFI

// A program still starting for a tab: what the tab says until then, and what asking for the same program again finds.
// Its end comes once, when the launch lands, fails or is withdrawn.
@MainActor
final class TerminalOpening {
    enum Request: Equatable {
        case client(database: String, script: TerminalCliScript?)
        case sshShell
    }

    // Nil for a Reopen, which its own tab already keeps to one at a time.
    let request: Request?
    let title: String
    let onEnd: @MainActor () -> Void

    init(request: Request? = nil, title: String, onEnd: @escaping @MainActor () -> Void) {
        self.request = request
        self.title = title
        self.onEnd = onEnd
    }

    static func title(for client: TerminalCLIRegistry.Client?) -> String {
        guard let client else { return String(localized: "Opening the client…") }
        return String(format: String(localized: "Opening %@…", comment: "A database client is starting in a terminal"), client.name)
    }

    static var sshShellTitle: String { String(localized: "Opening the SSH shell…") }
}
