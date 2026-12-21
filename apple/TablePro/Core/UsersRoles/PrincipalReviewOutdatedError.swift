import Foundation

struct PrincipalReviewOutdatedError: LocalizedError {
    var errorDescription: String? {
        String(
            localized: """
                Users, roles or their privileges changed on the server since the list was read. Nothing was applied. \
                Refresh, then review the changes again.
                """
        )
    }
}

struct PrincipalReviewUncheckedError: LocalizedError {
    let reason: String

    var errorDescription: String? {
        String(
            format: String(
                localized: "The server could not be read to check this review, so nothing was applied. %@"
            ),
            reason
        )
    }
}
