//
//  VaultText.swift
//  TablePro
//

import Foundation
import TableProFFI

internal enum VaultKeyAction: Equatable {
    case start
    // The first vault's key is the team's.
    case createTeamKeys
    // `keysChanged`: the new key is accepted first, which is another sheet than the words of a key never compared.
    case compare(VaultPersonInfo, keysChanged: Bool = false)
    case showMyWords
    case checkAgain
    case compareRestart
    case changeKeyWithoutThem

    var title: String {
        switch self {
        case .start: String(localized: "Create Key")
        case .createTeamKeys: String(localized: "Create Team Keys")
        case .compare, .compareRestart: String(localized: "Compare Words…")
        case .showMyWords: String(localized: "Show My Words…")
        case .checkAgain: String(localized: "Check Again")
        case .changeKeyWithoutThem: String(localized: "Change Key Without Them…")
        }
    }
}

// What a vault's page says about its key, and the one thing this person can do about it here.
internal struct VaultKeyNote: Equatable {
    let text: String
    // What ends it, and who does that.
    var detail: String?
    let severity: NoticeSeverity
    var action: VaultKeyAction?

    var fullText: String { [text, detail].compactMap { $0 }.joined(separator: " ") }
}

// Who reads the note: the sentences name the Owner, and say "you" where the reader is the one to act.
internal struct VaultKeyReader: Equatable {
    var vaultName: String
    var role: TeamRoleTag?
    // Nil where the vault's people aren't known, as above the library's lists.
    var owner: VaultPersonInfo?
    // Of whoever's words the key waits for, when they were taken out since.
    var absence: TeamAbsence?

    var isOwner: Bool { role == .owner }
    var manages: Bool { role == .owner || role == .admin }
}

internal enum VaultText {
    static func name(_ person: VaultPersonInfo) -> String {
        person.name ?? person.email ?? (person.isSelf ? String(localized: "You") : TeamMemberKeys.unnamed(person.account))
    }

    static func title(_ person: VaultPersonInfo) -> String {
        person.isSelf && (person.name ?? person.email) != nil
            ? String(format: String(localized: "%@ (You)"), name(person))
            : name(person)
    }

    static func roleName(_ role: TeamRoleTag) -> String {
        switch role {
        case .owner: String(localized: "Owner")
        case .admin: String(localized: "Can manage")
        case .editor: String(localized: "Can edit")
        case .member: String(localized: "Can view")
        }
    }

    static func permission(of member: VaultMemberInfo) -> String {
        member.hasSeat ? roleName(member.role) : String(localized: "No access")
    }

    static func names(_ people: [VaultPersonInfo], _ type: ListFormatStyle<StringStyle, [String]>.ListType) -> String {
        let others = people.filter { !$0.isSelf }.map(name)
        let listed = people.contains(where: \.isSelf) ? others + [String(localized: "you", comment: "The last name in a list of people")] : others
        return listed.formatted(.list(type: type))
    }

    // MARK: - The key

    // Nil when there is nothing to say: the vault opens, and so it does for whoever is added.
    static func note(_ key: VaultKeyInfo, for reader: VaultKeyReader) -> VaultKeyNote? {
        let vault = reader.vaultName
        switch key {
        case .reading:
            return VaultKeyNote(
                text: String(format: String(localized: "TablePro is still reading the key of “%@”."), vault),
                severity: .info
            )
        case .noKey(let by) where by.isSelf:
            return VaultKeyNote(
                text: String(format: String(localized: "“%@” has no key yet. Nobody can share anything in it until you create the key."), vault),
                severity: .info,
                action: .start
            )
        case .noKey(let by):
            return VaultKeyNote(
                text: String(
                    format: String(localized: "“%1$@” has no key yet. Nobody can share anything in it until %2$@ creates the key."),
                    vault,
                    name(by)
                ),
                severity: .info
            )
        case .starting(let wait):
            return note(wait, vault: vault)
        case .unconfirmed(let ends):
            let (text, action) = end(ends, for: reader)
            return VaultKeyNote(
                text: String(format: String(localized: "You can't open “%@” yet."), vault),
                detail: text,
                severity: .warning,
                action: action
            )
        case .keysChanged(let person):
            return VaultKeyNote(
                text: String(
                    format: String(localized: "%1$@'s keys changed. Compare their words before this Mac uses the newest key of “%2$@”."),
                    name(person),
                    vault
                ),
                detail: joined(newestKeyWaits, absent(person, reader)),
                severity: .warning,
                action: .compare(person, keysChanged: true)
            )
        case .wordsDiffer(let person):
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        %1$@'s words or keys didn't match on one of your devices. Compare them again before this Mac uses the newest \
                        key of “%2$@”.
                        """),
                    name(person),
                    vault
                ),
                detail: joined(newestKeyWaits, absent(person, reader)),
                severity: .warning,
                action: .compare(person)
            )
        case .refused(let ends):
            let (text, action) = end(ends, for: reader)
            return VaultKeyNote(
                text: String(
                    format: String(localized: "This Mac doesn't use the key of “%@”, because nobody whose keys it can check stands behind it."),
                    vault
                ),
                detail: text,
                severity: .warning,
                action: action
            )
        case .held(nil):
            return nil
        case .held(let ends?):
            let (text, action) = end(ends, for: reader)
            return VaultKeyNote(
                text: String(format: String(localized: "You can open “%@”, but someone you add may not be able to yet."), vault),
                detail: text,
                severity: .info,
                action: action
            )
        case .stopped:
            return VaultKeyNote(
                text: String(format: String(localized: "This Mac stopped using the key of “%@”."), vault),
                severity: .warning
            )
        }
    }

    private static func note(_ wait: VaultKeyWaitInfo, vault: String) -> VaultKeyNote {
        switch wait {
        case .pass:
            return VaultKeyNote(
                text: String(format: String(localized: "This Mac creates the key of “%@” the next time it syncs."), vault),
                severity: .info
            )
        case .compareOwner(let owner):
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        %1$@ owns the team and opens every vault. Compare %1$@'s words, and this Mac creates the key of “%2$@”. Nobody \
                        can share anything in it before that.
                        """),
                    name(owner),
                    vault
                ),
                severity: .warning,
                action: .compare(owner)
            )
        case .ownerKeysChanged(let owner):
            return VaultKeyNote(
                text: String(
                    format: String(localized: "%1$@ owns the team, and their keys changed. Compare their words before this Mac creates the key of “%2$@”."),
                    name(owner),
                    vault
                ),
                severity: .warning,
                action: .compare(owner, keysChanged: true)
            )
        case .ownerWordsDiffer(let owner):
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        %1$@ owns the team, and their words or keys didn't match on one of your devices. Compare them again before this \
                        Mac creates the key of “%2$@”.
                        """),
                    name(owner),
                    vault
                ),
                severity: .warning,
                action: .compare(owner)
            )
        case .ownerKeys(let owner):
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        This Mac can't create the key of “%1$@” yet. It waits for the newest keys of %2$@, which the server or their \
                        TablePro sends.
                        """),
                    vault,
                    name(owner)
                ),
                severity: .info
            )
        case .ownerUnknown:
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        This Mac can't tell who owns the team, and the Owner has to open “%@” too. Once their name shows under People, \
                        create the key.
                        """),
                    vault
                ),
                severity: .warning,
                action: .start
            )
        }
    }

    // What has to happen, by whom. Nothing is said to happen by itself unless an app does it with no person.
    private static func end(_ end: VaultKeyEndInfo, for reader: VaultKeyReader) -> (String, VaultKeyAction?) {
        switch end {
        case .opens(let people):
            guard people.contains(where: { !$0.isSelf }) else {
                return (
                    String(localized: "TablePro on another of your computers has to change the key. It may ask you something first."),
                    nil
                )
            }
            return (
                String(
                    format: String(localized: "TablePro has to change the key on a computer of %@. It may ask them something first."),
                    names(people, .or)
                ),
                nil
            )
        case .settleAlert(let person):
            return (
                joined(
                    String(format: String(localized: "First compare %@'s words, because their keys changed or didn't match."), name(person)),
                    absent(person, reader) ?? neverMatch(person, reader)
                ),
                compare(person)
            )
        case .confirmFirst(let people):
            let only = people.count == 1 ? people.first : nil
            return (
                String(
                    format: String(localized: "Confirm %@ under People, even if they could open it before. Then this Mac changes the key."),
                    names(people, .and)
                ),
                only.flatMap(compare)
            )
        case .ownerSetsUpKeys(let owner, let by):
            if owner.isSelf {
                return (
                    String(
                        format: String(localized: """
                            Set up your keys in Settings > Account > End-to-End Encryption. Then you have to be confirmed by %@.
                            """),
                        names(by, .or)
                    ),
                    nil
                )
            }
            return (
                String(
                    format: String(localized: "%1$@ owns the team and hasn't set up their keys. After that they have to be confirmed by %2$@."),
                    name(owner),
                    names(by, .or)
                ),
                nil
            )
        case .confirm(let person, let by):
            if person.isSelf {
                return (
                    String(format: String(localized: "You have to be confirmed by %@. Show them your words."), names(by, .or)),
                    .showMyWords
                )
            }
            if by.contains(where: \.isSelf) {
                return (
                    String(format: String(localized: "Compare %@'s words and confirm them."), name(person)),
                    compare(person)
                )
            }
            return (
                String(format: String(localized: "%1$@ has to be confirmed by %2$@."), name(person), names(by, .or)),
                nil
            )
        case .makeAdmin(let people, let otherwise):
            let first = reader.isOwner
                ? String(
                    format: String(localized: "The people who have its key can't confirm anyone. Give “Can manage” to %@ under People."),
                    names(people, .or)
                )
                : String(
                    format: String(localized: "The people who have its key can't confirm anyone. %1$@ has to give “Can manage” to %2$@."),
                    ownerName(reader),
                    names(people, .or)
                )
            return (first + " " + ifNothingComes(of: people, otherwise, reader), nil)
        case .compare(let person):
            if reader.isOwner {
                return (
                    String(format: String(localized: "Compare %@'s words first."), name(person)),
                    compare(person)
                )
            }
            if person.isSelf {
                return (
                    String(format: String(localized: "%@ has to compare words with you. Show them yours."), ownerName(reader)),
                    .showMyWords
                )
            }
            return (
                String(format: String(localized: "%1$@ has to compare words with %2$@."), ownerName(reader), name(person)),
                nil
            )
        case .holderSigns(let people, let otherwise) where people.allSatisfy(\.isSelf):
            let first = String(localized: "Another of your computers may have the key, so open TablePro there first.")
            return (first + " " + ifNothingComes(of: people, otherwise, reader), nil)
        case .holderSigns(let people, let otherwise):
            let first = reader.isOwner
                ? String(
                    format: String(localized: "TablePro has to sync twice on %@. Then you can compare words with someone who has the key."),
                    computers(of: people)
                )
                : String(
                    format: String(localized: "TablePro has to sync twice on %1$@. Then %2$@ can compare words with someone who has the key."),
                    computers(of: people),
                    ownerName(reader)
                )
            return (first + " " + ifNothingComes(of: people, otherwise, reader), nil)
        case .addBack(let person):
            return (
                reader.isOwner
                    ? String(
                        format: String(localized: """
                            Add %@ to this vault again with “Can manage”. If that account is gone, nobody can open what is in the vault, and \
                            you can only delete it.
                            """),
                        name(person)
                    )
                    : String(
                        format: String(localized: "%1$@ has to add %2$@ to this vault again with “Can manage”."),
                        ownerName(reader),
                        name(person)
                    ),
                nil
            )
        case .keyLost:
            return (
                reader.isOwner
                    ? String(localized: "TablePro knows nobody who still has its key, so nobody can open what is in it. You can only delete the vault.")
                    : String(
                        format: String(localized: """
                            TablePro knows nobody who still has its key, so nobody can open what is in it. %@ can only delete the vault.
                            """),
                        ownerName(reader)
                    ),
                nil
            )
        }
    }

    // True of a vault this Mac opened before under an older key, and of one it never opened.
    private static var newestKeyWaits: String {
        String(localized: "Until then you don't see what others change in it, and your own changes wait on this Mac. Nothing is lost.")
    }

    private static func joined(_ first: String, _ second: String?) -> String {
        [first, second].compactMap { $0 }.joined(separator: " ")
    }

    private static func absent(_ person: VaultPersonInfo, _ reader: VaultKeyReader) -> String? {
        reader.absence.map { TeamKeysPresentation.absenceText(name(person), from: $0) }
    }

    // It differs for the Owner, and there is nobody to take out once they are gone, so it waits for the vault's people.
    private static func neverMatch(_ person: VaultPersonInfo, _ reader: VaultKeyReader) -> String? {
        guard let owner = reader.owner else { return nil }
        if person.account == owner.account {
            return String(localized: "If the words never match, they have to replace their recovery key, and you compare again.")
        }
        return reader.manages
            ? String(localized: "If the words never match, remove them from the vault.")
            : String(localized: "If the words never match, someone with “Can manage” has to remove them from the vault.")
    }

    // Whoever used the key first is named first, so this account's other computers keep their place.
    private static func computers(of people: [VaultPersonInfo]) -> String {
        let others = names(people.filter { !$0.isSelf }, .or)
        guard people.contains(where: \.isSelf) else {
            return String(
                format: String(localized: "a computer of %@", comment: "Follows “sync twice on”. The names of one or more people"),
                others
            )
        }
        return people.first?.isSelf == true
            ? String(
                format: String(localized: "another of your computers or a computer of %@", comment: "Follows “sync twice on”"),
                others
            )
            : String(
                format: String(localized: "a computer of %@ or another of yours", comment: "Follows “sync twice on”"),
                others
            )
    }

    private static func ifNothingComes(of people: [VaultPersonInfo], _ otherwise: VaultKeyElseInfo, _ reader: VaultKeyReader) -> String {
        switch otherwise {
        case .addBack(let person):
            return reader.isOwner
                ? String(
                    format: String(localized: "If their TablePro can't open the vault either, add %@ to it again with “Can manage”."),
                    name(person)
                )
                : String(
                    format: String(localized: "If their TablePro can't open the vault either, %1$@ has to add %2$@ to it again with “Can manage”."),
                    ownerName(reader),
                    name(person)
                )
        case .deleteOnceRefused:
            return onlyDeletingIsLeft(people, reader)
                + " " + String(localized: "One of these computers could open it before, so check them all first.")
        case .delete:
            return onlyDeletingIsLeft(people, reader)
        }
    }

    // This account's other computers count too, whoever the people are.
    private static func onlyDeletingIsLeft(_ people: [VaultPersonInfo], _ reader: VaultKeyReader) -> String {
        let owner = ownerName(reader)
        if people.allSatisfy(\.isSelf) {
            return reader.isOwner
                ? String(localized: "If none of your computers can open the vault, you can only delete it.")
                : String(format: String(localized: "If none of your computers can open the vault, %@ can only delete it."), owner)
        }
        return reader.isOwner
            ? String(localized: "If none of their computers or yours can open the vault, you can only delete it.")
            : String(format: String(localized: "If none of their computers or yours can open the vault, %@ can only delete it."), owner)
    }

    private static func ownerName(_ reader: VaultKeyReader) -> String {
        reader.owner.map(name) ?? String(localized: "The owner", comment: "The owner of a team whose name isn't known, at the start of a sentence")
    }

    private static func compare(_ person: VaultPersonInfo) -> VaultKeyAction? {
        person.isSelf ? nil : .compare(person)
    }

    // What `team_keys` says of a key this Mac had: the vault's own state doesn't tell why it stopped, or that it is due a
    // change. A first vault has only this, and `firstVaultOf` names its team, whose page holds what is done about it.
    static func note(_ status: TeamKeyStatus, for reader: VaultKeyReader, firstVaultOf teamName: String?) -> VaultKeyNote? {
        let vault = reader.vaultName
        switch status {
        case .holder:
            return nil
        case .readingKeys:
            return note(.reading, for: reader)
        case .noKeys(let canCreate) where teamName != nil:
            return VaultKeyNote(
                text: canCreate
                    ? String(localized: "This vault has no key yet.")
                    : String(localized: "The owner hasn't made this vault's key yet."),
                severity: .info,
                action: canCreate ? .createTeamKeys : nil
            )
        case .noKeys, .noHolderLeft, .awaitingAnotherAdmin:
            guard let teamName else { return note(.stopped, for: reader) }
            return VaultKeyNote(
                text: String(
                    format: String(localized: "You can't open “%1$@” yet. The page of “%2$@” in Settings > Account > Teams says what it needs."),
                    vault,
                    teamName
                ),
                severity: .warning
            )
        case .awaitingConfirmation:
            return VaultKeyNote(
                text: String(
                    format: String(localized: "You can't open “%@” yet. Someone with “Can manage” has to confirm you. Show them your words."),
                    vault
                ),
                severity: .warning,
                action: .showMyWords
            )
        case .ended:
            return VaultKeyNote(
                text: String(
                    format: String(localized: "This Mac can't change “%@” anymore, because the vault's key ended here. Share its items again in a new vault."),
                    vault
                ),
                severity: .error
            )
        case .updateNeeded:
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        Keys “%@” uses may have been changed by a newer version of TablePro. Update TablePro on this Mac. If it's already \
                        up to date, check again.
                        """),
                    vault
                ),
                severity: .warning,
                action: .checkAgain
            )
        case .stoppedCatchUp:
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        This Mac stopped using the key of “%@”, because it couldn't check a newer one. Someone with “Can manage” who had \
                        the key before that has to confirm this Mac again.
                        """),
                    vault
                ),
                severity: .warning
            )
        case .restoreWait:
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        The server lost the key of “%@” when it was restored. This Mac goes on once the computer that made the key opens \
                        TablePro online.
                        """),
                    vault
                ),
                severity: .info
            )
        case .restartHeld:
            return VaultKeyNote(
                text: String(
                    format: String(localized: "The key of “%@” was started over. Compare the words of the person who did it before this Mac uses it."),
                    vault
                ),
                severity: .warning,
                action: .compareRestart
            )
        case .newestKeyWaits(let wait):
            return note(wait.wordsDiffer ? .wordsDiffer(person: wait.person) : .keysChanged(person: wait.person), for: reader)
        case .rotationDue:
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        Changes to “%@” are waiting. They go out once TablePro on a computer of someone in the vault finishes changing \
                        its key.
                        """),
                    vault
                ),
                severity: .info
            )
        case .rotationWaits(let members):
            guard reader.manages else {
                return VaultKeyNote(
                    text: String(
                        format: String(localized: "Changes to “%@” are waiting. They go out once someone with “Can manage” finishes changing its key."),
                        vault
                    ),
                    severity: .info
                )
            }
            let unconfirmed = members.filter { $0.status == .awaitingConfirmation }
            if !unconfirmed.isEmpty {
                return VaultKeyNote(
                    text: String(
                        format: String(localized: """
                            Changes to “%1$@” are waiting, because its key has to change. First confirm %2$@ again under People, or remove \
                            them.
                            """),
                        vault,
                        TeamKeysPresentation.names(unconfirmed)
                    ),
                    severity: .warning
                )
            }
            return VaultKeyNote(
                text: String(
                    format: String(localized: """
                        Changes to “%1$@” are waiting, because this version of TablePro can't read the newest keys of %2$@. Update TablePro \
                        on this Mac. If it's already up to date, change the vault's key without them.
                        """),
                    vault,
                    TeamKeysPresentation.names(members)
                ),
                severity: .warning,
                action: .changeKeyWithoutThem
            )
        }
    }

    // MARK: - People

    // Nil for someone who opens the vault: only what is in the way is said. Without a key there is nothing to open, and a
    // reader who can't open the vault can't tell who can: the page's note says what is waited for, once.
    static func status(
        of member: VaultMemberInfo,
        keys: TeamMemberKeys?,
        teamName: String,
        vaultHasKey: Bool,
        readerOpensIt: Bool,
        keysOnTheWay: Bool = false
    ) -> String? {
        let isYou = member.person.isSelf
        guard member.hasSeat else {
            return String(
                format: isYou
                    ? String(localized: "No seat in “%1$@”, so the vault is closed to you. With a seat you have “%2$@” again.")
                    : String(localized: "No seat in “%1$@”, so the vault is closed to them. With a seat they have “%2$@” again."),
                teamName,
                roleName(member.role)
            )
        }
        guard vaultHasKey else { return nil }
        let noKeys = switch (isYou, keysOnTheWay) {
        case (true, _): String(localized: "You haven't set up your keys")
        case (false, true): String(localized: "Their newest keys aren't here yet")
        case (false, false): String(localized: "Hasn't set up their keys")
        }
        guard member.hasKeys else { return noKeys }
        switch keys?.status {
        case nil, .holder: return nil
        case .awaitingConfirmation:
            return readerOpensIt ? String(localized: "Can't open it until someone confirms them") : nil
        case .noKeys: return noKeys
        case .alert: return String(localized: "Keys changed")
        case .wordsDiffer: return String(localized: "Their words or keys didn't match on one of your devices")
        case .updateNeeded: return String(localized: "May use a newer TablePro. Update this Mac to share keys with this person.")
        }
    }

    // MARK: - Questions

    static func removal(of person: String, from vault: String) -> (title: String, message: String) {
        (
            String(format: String(localized: "Remove %1$@ from “%2$@”?"), person, vault),
            String(
                format: String(localized: """
                    %@'s devices drop the vault at their next sync. Until its key has changed, they may still read what's new in it. \
                    Change the passwords they could see: this page lists them next.
                    """),
                person
            )
        )
    }

    static func riskyRemoval(
        of person: VaultPersonInfo,
        from vault: String,
        _ risk: VaultRemovalRisk
    ) -> (title: String, message: String) {
        let loss = String(
            format: String(localized: """
                This Mac doesn't have the key of “%1$@”. If %2$@ is the last person who has it, everything in the vault is lost for \
                everyone: its connections, queries and saved passwords. Nobody can bring it back.
                """),
            vault,
            name(person)
        )
        let others = risk.confirmers.filter { !$0.isSelf }
        var first: [String] = []
        if risk.confirmers.contains(where: \.isSelf) {
            first.append(String(localized: "Another of your computers may have the key, so open TablePro there first."))
        }
        if !others.isEmpty {
            first.append(String(
                format: String(localized: "%1$@ can still confirm you. Get the key that way first, then remove %2$@."),
                names(others, .or),
                name(person)
            ))
        }
        if first.isEmpty {
            first.append(String(localized: "TablePro knows nobody who can still confirm you."))
        }
        return (
            String(format: String(localized: "Remove %1$@ from “%2$@”?"), name(person), vault),
            loss + "\n\n" + first.joined(separator: " ")
        )
    }

    // Nil when the edits couldn't be read.
    private static func keptNote(_ unsent: Int?) -> String? {
        let place = String(localized: "They stay on this Mac until you discard them in Settings > Account > Teams.")
        switch unsent {
        case nil: return String(localized: "Changes you made here may not have been sent yet.") + " " + place
        case 0?: return nil
        case 1?:
            return String(localized: """
                1 change you made here wasn't sent. It stays on this Mac until you discard it in Settings > Account > Teams.
                """)
        case let count?:
            return String(format: String(localized: "%lld changes you made here weren't sent."), Int64(count)) + " " + place
        }
    }

    static func keptTitle(_ kept: TeamLibraryKeptEdits) -> String {
        kept.name.map { String(format: String(localized: "Changes Not Sent to “%@”"), $0) } ?? String(localized: "Changes That Weren't Sent")
    }

    static func keptFooter(_ kept: TeamLibraryKeptEdits) -> String {
        var parts = [String(localized: """
            You no longer have access, so these can't be sent. If someone adds you again, they're sent. This Mac keeps them until you \
            discard them.
            """)]
        if kept.changes.contains(where: { $0.item.kind == .connection }) {
            parts.append(String(localized: "Changes to connections and their passwords can't be copied."))
        }
        return parts.joined(separator: " ")
    }

    static func keptKind(_ change: TeamLibraryKeptEdits.Change) -> String {
        let kind = switch change.item.kind {
        case .connection: String(localized: "Connection")
        case .folder: String(localized: "Folder")
        case .query: String(localized: "Query")
        }
        return change.isDeletion ? String(format: String(localized: "%@, deleted"), kind) : kind
    }

    static func discarding(_ kept: TeamLibraryKeptEdits, isCopied: Bool) -> (title: String, message: String) {
        let message = if !isCopied {
            String(localized: "Nobody else has these changes, and they can't be brought back.")
        } else if kept.copyable.count == kept.changes.count {
            String(localized: "The copies in My Queries stay.")
        } else {
            String(localized: "The copies in My Queries stay. Nobody else has the other changes, and they can't be brought back.")
        }
        return (
            kept.changes.count == 1
                ? String(localized: "Discard 1 Change?")
                : String(format: String(localized: "Discard %lld Changes?"), Int64(kept.changes.count)),
            message
        )
    }

    static func leaving(vault: String, unsent: Int?, isOnlyHolder: Bool) -> (title: String, message: String) {
        var parts: [String] = []
        if isOnlyHolder {
            parts.append(String(localized: """
                You're the only person who has the vault's key. If you leave, nobody can ever open its connections, queries and saved \
                passwords again.
                """))
        }
        // Not "leave this Mac": a change never sent stays.
        let gone = String(localized: """
            Its connections, queries and saved passwords leave your lists now and your other devices at their next sync.
            """)
        let back = String(localized: "Someone with “Can manage” has to add you again.")
        parts.append(isOnlyHolder ? gone : gone + " " + back)
        keptNote(unsent).map { parts.append($0) }
        return (String(format: String(localized: "Leave “%@”?"), vault), parts.joined(separator: "\n\n"))
    }

    static func deletion(vault: String, isUsed: Bool, unsent: Int?) -> (title: String, message: String) {
        let whole = isUsed
            ? String(localized: """
                Its connections, queries and saved passwords are deleted for everyone in it, and go from their devices once those \
                sync. Nobody can restore them. The databases stay, and so do the connections and queries in each person's own lists.
                """)
            : String(localized: "Nothing was shared in it yet. It goes for everyone in it, and nobody can restore it.")
        return (
            String(format: String(localized: "Delete “%@”?"), vault),
            [whole, keptNote(unsent)].compactMap(\.self).joined(separator: "\n\n")
        )
    }

    static func ownerCantOpenNote(_ owner: VaultPersonInfo, action: VaultKeyAction?) -> VaultKeyNote {
        VaultKeyNote(
            text: String(
                format: String(localized: """
                    %@ owns the team and can't open this vault yet. If everyone who can open it leaves or loses their keys, what is in it \
                    is lost.
                    """),
                name(owner)
            ),
            severity: .info,
            action: action
        )
    }

    static var unlistedOwnerNote: VaultKeyNote {
        VaultKeyNote(
            text: String(localized: """
                TablePro can't tell who owns the team, or whether the Owner can open this vault. If everyone who can open it leaves or loses \
                their keys, what is in it is lost.
                """),
            severity: .warning
        )
    }

    // Of a new vault. Not found is the team here, never the vault.
    @MainActor static func makeFailure(_ error: any Error, mayExist: Bool) -> String? {
        var reason = failure(error, naming: true)
        if case .Failed(let info)? = error as? CoreError, info.code == "sync.not_found" {
            reason = String(localized: "The team takes no new vault, or you're no longer in it.")
        }
        guard mayExist else { return reason }
        let note = String(localized: "The vault may be there already, so its name can't change now. Trying again makes no second one.")
        return reason.map { joined($0, note) } ?? note
    }

    // The one who has the vault's key alone, told when they make it (core ADR 0160).
    static func onlyHolderNote(owner: VaultPersonInfo) -> String {
        guard !owner.isSelf else {
            return String(localized: """
                Until someone you add can open the vault, you're the only one with its key. If you lose your devices and your recovery key, \
                what is in it is lost.
                """)
        }
        return String(
            format: String(localized: """
                %@ owns the team and can open this vault too. Until they or someone you add has its key, only you can open it. If you \
                leave before that, everything in it is lost.
                """),
            name(owner)
        )
    }

    static var unknownOwnerNote: String {
        String(localized: "This Mac can't tell who owns the team, and the Owner has to open the vault too.")
    }

    static var permissionsNote: String {
        String(localized: """
            People who can view can also connect and see saved passwords. To keep a database read-only, use a read-only database user.
            """)
    }

    static var firstVaultNote: String {
        String(localized: """
            Whoever joins the team is in this vault, its first. Everyone here has their role in the team, which changes on the web.
            """)
    }

    static func noSeatNote(team: String) -> String {
        String(
            format: String(localized: "You have no seat in “%@”, so this vault is closed to you. The team's owner gives seats on the web."),
            team
        )
    }

    static var unnamedNote: String {
        String(localized: """
            TablePro couldn't read everyone's name. An older server tells names only to the team's owner and admins. The letters tell people \
            apart.
            """)
    }

    static func peopleNote(of vault: VaultInfo) -> String {
        let hasUnnamed = vault.people.contains { !$0.person.isSelf && $0.person.name == nil && $0.person.email == nil }
        return ([permissionsNote] + (vault.isFirst ? [firstVaultNote] : []) + (hasUnnamed ? [unnamedNote] : [])).joined(separator: " ")
    }

    static var pausedNote: String {
        String(localized: """
            The team's plan or the server's license no longer covers changes. Until it's renewed, nobody can add people here, change \
            what they can do or rename the vault. You can still remove people.
            """)
    }

    static var pausedListNote: String {
        String(localized: "The team's plan or the server's license no longer covers changes, so nobody can make a vault until it's renewed.")
    }

    static var nameNote: String {
        String(localized: "The server can read the name, but nothing in the vault.")
    }

    static func limitNote(_ limit: UInt32, team: String) -> String {
        String(format: String(localized: "“%1$@” has %2$lld vaults, the most a team can have."), team, Int64(limit))
    }

    // MARK: - Failures

    // Nil for a cancel, which shows nothing. `naming` is a call that sends a name.
    @MainActor
    static func failure(_ error: any Error, person: String? = nil, naming: Bool = false) -> String? {
        guard case .Failed(let info)? = error as? CoreError else { return TeamKeysFailureText.message(error) }
        switch info.code {
        case "sync.too_many_vaults":
            return String(localized: "The team has as many vaults as a team can have. Delete one first.")
        case "sync.seat_required":
            return String(localized: "You need a seat in the team for this. Ask the team's owner for one.")
        case "sync.person_needs_seat":
            guard let person else { return String(localized: "This person has no seat in the team.") }
            return String(format: String(localized: "%@ has no seat in the team. The team's owner gives seats on the web."), person)
        case "sync.feature_required", "sync.license_expired":
            return String(localized: "The team's plan takes no changes to vaults right now. Nothing in them is lost.")
        case "sync.vault_owner_fixed":
            return String(localized: "The team's owner is in every vault and keeps their role.")
        case "sync.vault_role_required":
            return String(localized: "Your role in this vault doesn't allow this.")
        case "sync.first_vault":
            if let person {
                return String(format: String(localized: "The role of %@ in the team changed just now. Try again."), person)
            }
            return String(localized: "This is the team's first vault. Roles in it are the ones in the team, and it can't be deleted.")
        case "sync.validation_failed":
            guard naming else { return String(localized: "The server refused this change as it stands.") }
            return String(localized: "A name has 1 to 100 characters.")
        case "sync.not_found":
            return String(localized: "This vault isn't there anymore, or you're no longer in it.")
        default:
            return TeamKeysFailureText.message(error)
        }
    }
}
