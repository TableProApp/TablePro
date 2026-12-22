import Foundation

struct PrincipalApplyError: LocalizedError {
    enum Disposition: Equatable {
        case rolledBack
        case applied
        // Inside a transaction the session already held, which the app must not end.
        case pendingInSessionTransaction
    }

    let disposition: Disposition
    // Already masked: a server quotes the SQL it refuses, password included.
    let reason: String
    // As the review listed them, passwords masked.
    let ran: [String]
    let failed: String?
    // The connection went before the server answered, so the failed statement may have run.
    let failedMayHaveRun: Bool
    let notRun: [String]

    var errorDescription: String? {
        reason
    }

    // Some of the batch may be on the server, so what is staged no longer says what is left to do.
    var mayHaveChangedServer: Bool {
        guard disposition != .rolledBack else { return false }
        return !ran.isEmpty || failedMayHaveRun
    }

    // Written once the list was read again, so it names only what the user can see.
    func report(listReadAgain: Bool) -> String {
        guard mayHaveChangedServer else { return reason }
        var lines = [reason, outcome(listReadAgain: listReadAgain)]
        if !ran.isEmpty {
            lines.append(String(localized: "Ran:"))
            lines += ran
        }
        if let failed {
            lines.append(failedMayHaveRun ? String(localized: "Failed, and may have run:") : String(localized: "Failed:"))
            lines.append(failed)
        }
        if !notRun.isEmpty {
            lines.append(String(localized: "Not run:"))
            lines += notRun
        }
        return lines.joined(separator: "\n")
    }

    private func outcome(listReadAgain: Bool) -> String {
        let kept: String = switch disposition {
        case .rolledBack, .applied:
            String(localized: "This connection does not roll back user and role changes, so what ran stays on the server.")
        case .pendingInSessionTransaction:
            String(
                localized: """
                    What ran is inside the transaction already open on this connection. Commit it to keep it, or roll \
                    it back to discard it.
                    """
            )
        }
        let cleared = listReadAgain
            ? String(localized: "The staged changes were cleared and the list was read again.")
            : String(localized: "The staged changes were cleared. The list could not be read again, so refresh it.")
        return "\(kept) \(cleared)"
    }
}
