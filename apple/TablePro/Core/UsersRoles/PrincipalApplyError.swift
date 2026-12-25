import Foundation

struct PrincipalApplyError: LocalizedError {
    enum Disposition: Equatable {
        case rolledBack
        case applied
        // The connection went before the server answered the COMMIT.
        case unconfirmed
        // The server refused the ROLLBACK, so what ran waits in a transaction still open on the session.
        case leftOpen

        init(_ outcome: WriteTransactionOutcome) {
            switch outcome {
            case .committed: self = .applied
            case .rolledBack: self = .rolledBack
            case .unconfirmed: self = .unconfirmed
            case .stillOpen: self = .leftOpen
            }
        }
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
    // What the statements that ran left behind, which nobody can read again.
    var issuedSecrets: [IssuedPrincipalSecret] = []

    var errorDescription: String? {
        reason
    }

    // Some of the batch may be on the server, so what is staged no longer says what is left to do.
    // A transaction left open can still be committed, so what ran in it counts as run.
    var mayHaveChangedServer: Bool {
        switch disposition {
        case .rolledBack:
            false
        case .applied, .leftOpen:
            !ran.isEmpty || failedMayHaveRun
        case .unconfirmed:
            true
        }
    }

    // A read on the session now would list the open transaction's own changes, and the rollback the report asks for
    // takes them away again with nothing to read the list after it.
    var readsListAgain: Bool {
        mayHaveChangedServer && disposition != .leftOpen
    }

    // Written once the list was read again, so it names only what the user can see.
    func report(listReadAgain: Bool) -> String {
        guard mayHaveChangedServer else {
            return disposition == .leftOpen ? "\(reason)\n\(Self.leftOpenNote)" : reason
        }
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
            String(localized: "The statements that ran stay on the server.")
        case .leftOpen:
            Self.leftOpenNote
        case .unconfirmed:
            String(
                localized: """
                    The connection closed before the server answered the commit, so TablePro cannot tell whether the \
                    change was kept.
                    """
            )
        }
        let cleared: String = if !readsListAgain {
            String(localized: "The staged changes were cleared. Refresh the list once the transaction ends.")
        } else if listReadAgain {
            String(localized: "The staged changes were cleared and the list was read again.")
        } else {
            String(localized: "The staged changes were cleared. The list could not be read again, so refresh it.")
        }
        return "\(kept) \(cleared)"
    }

    private static var leftOpenNote: String {
        String(
            localized: """
                The server refused the rollback, so the transaction is still open on this connection. Roll it back \
                before you go on.
                """
        )
    }
}
