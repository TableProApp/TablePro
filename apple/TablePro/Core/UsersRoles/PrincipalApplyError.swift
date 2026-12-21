import Foundation

struct PrincipalApplyError: LocalizedError {
    enum Disposition: Equatable {
        case rolledBack
        case applied
        // Inside a transaction the session already held, which the app must not end.
        case pendingInSessionTransaction
    }

    let appliedCount: Int
    let totalCount: Int
    let disposition: Disposition
    // Already masked: a server quotes the SQL it refuses, password included.
    let reason: String

    var errorDescription: String? {
        reason
    }

    var partialApplicationMessage: String? {
        guard appliedCount > 0 else { return nil }
        switch disposition {
        case .rolledBack:
            return nil
        case .applied:
            return String(
                format: String(
                    localized: """
                        %1$lld of %2$lld statements were applied. \
                        This connection does not roll back user and role changes.
                        """
                ),
                appliedCount,
                totalCount
            )
        case .pendingInSessionTransaction:
            return String(
                format: String(
                    localized: """
                        %1$lld of %2$lld statements ran inside the transaction already open on this \
                        connection. Commit it to keep them, or roll it back to discard them.
                        """
                ),
                appliedCount,
                totalCount
            )
        }
    }
}
