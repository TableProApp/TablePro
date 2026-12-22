import Foundation

struct PrincipalReviewOutdatedError: LocalizedError {
    var errorDescription: String? {
        String(
            localized: """
                Users, roles or their privileges changed on the server since this review was made. Nothing was \
                applied. Review the changes again to see them against the list as it is now.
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
