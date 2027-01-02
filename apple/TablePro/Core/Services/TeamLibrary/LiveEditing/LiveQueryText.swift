//
//  LiveQueryText.swift
//  TablePro
//

import Foundation
import TableProFFI

internal struct LiveNoticeText: Equatable {
    let severity: NoticeSeverity
    let title: String
    let detail: String
}

internal enum LiveQueryText {
    private static let staysHere = String(localized: "Your text stays in this tab.")

    static func status(_ phase: LivePhaseInfo, people: [String]) -> String {
        switch phase {
        case .together: here(people)
        case .catchingUp: String(localized: "Joining…")
        case .offline: String(localized: "You're offline. Your text stays in this tab.")
        case .waitingForKey: String(localized: "Waiting for the vault's key. Your text stays in this tab.")
        case .stopped: String(localized: "Editing together stopped.")
        }
    }

    static func here(_ people: [String]) -> String {
        switch people.count {
        case 0: String(localized: "Nobody else is here")
        case 1: String(format: String(localized: "%@ is here"), people[0])
        case 2: String(format: String(localized: "%1$@ and %2$@ are here"), people[0], people[1])
        default: String(format: String(localized: "%1$@ and %2$lld others are here"), people[0], people.count - 1)
        }
    }

    static func joined(_ names: [String]) -> String {
        String(format: String(localized: "%@ joined"), names.formatted(.list(type: .and)))
    }

    static func left(_ names: [String]) -> String {
        String(format: String(localized: "%@ left"), names.formatted(.list(type: .and)))
    }

    static func looseTabTitle(_ name: String) -> String {
        String(format: String(localized: "%@ (My Text)"), name)
    }

    static func notice(_ notice: LiveNotice, query: String, canStartOver: Bool, names: ([String]) -> [String]) -> LiveNoticeText {
        switch notice {
        case .ended(let end), .stopped(let end):
            ended(end, canStartOver: canStartOver)
        case .conflict:
            LiveNoticeText(
                severity: .warning,
                title: String(format: String(localized: "“%@” Was Saved Outside This Session"), query),
                detail: String(localized: "The saved text and the text here are different. Choose which one everyone goes on with.")
            )
        case .olderKey:
            LiveNoticeText(
                severity: .warning,
                title: String(localized: "Check This Text Before You Run It"),
                detail: String(localized: "Part of it was written before the vault's key changed. Somebody who is no longer in the vault can have written it.")
            )
        case .textMoved:
            LiveNoticeText(
                severity: .info,
                title: String(localized: "Your Text Is in Another Tab"),
                detail: String(
                    format: String(localized: "The others have another text. What you had is in “%@”."), looseTabTitle(query)
                )
            )
        case .sendingStopped:
            LiveNoticeText(
                severity: .warning,
                title: String(localized: "Your Changes Aren't Being Sent"),
                detail: String(localized: "The server turned down what you typed last. The others don't see it.")
            )
        case .tooLong:
            LiveNoticeText(
                severity: .warning,
                title: String(localized: "This Query Is Too Long to Edit Together"),
                detail: String(localized: "What you add isn't sent until the text is shorter. The others can see what you deleted.")
            )
        case .notStored:
            LiveNoticeText(
                severity: .warning,
                title: String(localized: "TablePro Can't Keep Unsent Changes on This Mac"),
                detail: String(localized: "Nothing is sent until it can. Check the free space on this Mac.")
            )
        case .changedWhileAway:
            LiveNoticeText(
                severity: .info,
                title: String(localized: "The Others Changed This Query While You Were Away"),
                detail: String(localized: "Your changes and theirs are merged. Read the text before you run it.")
            )
        case .uncompared(let accounts):
            LiveNoticeText(
                severity: .warning,
                title: String(localized: "TablePro Can't Tell Whether Everyone Has the Same Text"),
                detail: String(
                    format: String(localized: "Nothing has confirmed the text of %@ for a while. Ask before you run it."),
                    names(accounts).formatted(.list(type: .and))
                )
            )
        case .unconfirmed:
            LiveNoticeText(
                severity: .info,
                title: String(localized: "Nobody Here Has Confirmed This Text"),
                detail: String(localized: "It comes from the server, and nobody who has it is here. Read it before you run it.")
            )
        }
    }

    private static func ended(_ end: LiveEditingEnd, canStartOver: Bool) -> LiveNoticeText {
        let title = end.hadJoined
            ? String(localized: "Editing Together Stopped")
            : String(localized: "Couldn't Start Editing Together")
        return LiveNoticeText(severity: .warning, title: title, detail: reason(end, canStartOver: canStartOver))
    }

    private static func reason(_ end: LiveEditingEnd, canStartOver: Bool) -> String {
        let why: String? = switch end.code {
        case "sync.live.snapshot" where canStartOver:
            String(localized: "This Mac can't read the shared text. With Start Over, everyone who has the query open goes on from the text in their tab.")
        case "sync.live.snapshot":
            String(localized: "This Mac can't read the shared text. Ask somebody who can manage the vault to start over.")
        case "sync.live.split":
            String(localized: "The text here and the text of the others are no longer the same. Compare them before you join again.")
        case "sync.live.full":
            String(localized: "Too many people are editing this query. Try again later.")
        case "sync.live.format":
            String(localized: "The others use a newer TablePro. Update this one to join them.")
        case "sync.live.needs_key":
            String(localized: "This Mac doesn't have the vault's key yet.")
        case "sync.live.old_key":
            String(localized: "The vault's key changed while you were typing.")
        case "sync.live.open_here":
            String(localized: "The query is being edited together in another tab.")
        case "sync.live.not_kept":
            String(localized: "The others have another text. TablePro couldn't open a tab for yours, so it keeps yours and tries again the next time you join.")
        case "sync.live.starting":
            String(localized: "Somebody else is starting it. Try again in a moment.")
        case "sync.live.behind":
            String(localized: "The server hasn't answered yet.")
        case "sync.live.no_access":
            String(localized: "You no longer have access to the vault.")
        case "sync.live.gone", "sync.not_found":
            String(localized: "The query isn't in the vault anymore, or you can't change it.")
        case "sync.live.refused", "sync.vault_role_required", "sync.not_allowed":
            String(localized: "You can't change queries in this vault.")
        case "live_text.too_long":
            String(localized: "The query is too long to edit together.")
        case "sync.network":
            String(localized: "TablePro lost the connection.")
        case let code where code.hasPrefix("sync.") && !code.hasPrefix("sync.live."):
            TeamLibraryPublishing.failureText(TeamLibraryFailure(code: code))
        default:
            nil
        }
        guard let why else { return staysHere }
        return end.hadJoined ? "\(why) \(staysHere)" : why
    }

    static func runQuestion(_ warning: LiveRunWarning) -> (title: String, message: String) {
        switch warning {
        case .justChanged:
            (
                String(localized: "Somebody Just Changed This Statement"),
                String(localized: "It runs as it was when you chose Run.")
            )
        case .olderKey:
            (
                String(localized: "Run This Text?"),
                String(localized: "Part of it was written before the vault's key changed. Somebody who is no longer in the vault can have written it.")
            )
        }
    }
}
