import Foundation
import TableProFFI

// An alert about the account's own keys, which no team page shows.
internal struct AccountKeyNotice: Equatable, Identifiable {
    let id: String
    let text: String
    let severity: NoticeSeverity
}

internal enum AccountKeyNotices {
    // A conflict in the personal or history scope, and the account's own recovery key replaced, from this Mac or
    // another device (core ADR 0056, Rollback and Replace Recovery Key). A teammate's notices show on its team's page.
    static func notices(_ notices: [KeyNoticeInfo]) -> [AccountKeyNotice] {
        notices.compactMap { notice -> AccountKeyNotice? in
            switch notice.kind {
            case .ownRecoveryKeyReplaced:
                return AccountKeyNotice(
                    id: notice.id,
                    text: String(localized: "Your recovery key was replaced. Only the new one works from now on."),
                    severity: .info
                )
            case .conflict(let scope) where scope == "personal" || scope == "history":
                return AccountKeyNotice(
                    id: notice.id,
                    text: String(
                        localized: "The server offered keys for your account that differ from ones this Mac already checked. This Mac kept the ones it checked."
                    ),
                    severity: .error
                )
            default:
                return nil
            }
        }
    }
}
