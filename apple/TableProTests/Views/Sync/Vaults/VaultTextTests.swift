//
//  VaultTextTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import Testing

struct VaultTextTests {
    private static let mina = TeamVaultFixtures.mina
    private static let ana = TeamVaultFixtures.ana
    private static let bo = TeamVaultFixtures.bo
    private static let you = TeamVaultFixtures.you

    private static let ends: [VaultKeyEndInfo] = [
        .opens(people: [mina, bo]),
        .opens(people: [you]),
        .settleAlert(person: ana),
        .settleAlert(person: mina),
        .confirmFirst(people: [bo, ana]),
        .confirmFirst(people: [bo]),
        .ownerSetsUpKeys(owner: mina, by: [bo]),
        .ownerSetsUpKeys(owner: you, by: [bo]),
        .confirm(person: you, by: [mina, bo]),
        .confirm(person: mina, by: [you]),
        .confirm(person: mina, by: [bo]),
        .makeAdmin(people: [bo, ana], otherwise: .delete),
        .makeAdmin(people: [bo], otherwise: .addBack(person: ana)),
        .makeAdmin(people: [bo], otherwise: .deleteOnceRefused),
        .compare(with: bo),
        .compare(with: you),
        .holderSigns(people: [bo, you], otherwise: .delete),
        .holderSigns(people: [you], otherwise: .deleteOnceRefused),
        .holderSigns(people: [you, bo], otherwise: .addBack(person: ana)),
        .addBack(person: bo),
        .keyLost,
    ]

    private static let states: [VaultKeyInfo] = [
        .reading, .noKey(by: you), .noKey(by: bo), .stopped, .held(newcomersWait: nil),
        .keysChanged(person: ana), .wordsDiffer(person: ana),
        .starting(wait: .pass), .starting(wait: .compareOwner(owner: mina)), .starting(wait: .ownerKeysChanged(owner: mina)),
        .starting(wait: .ownerWordsDiffer(owner: mina)), .starting(wait: .ownerKeys(owner: mina)),
        .starting(wait: .ownerUnknown),
    ] + ends.flatMap { [.unconfirmed(ends: $0), .refused(ends: $0), .held(newcomersWait: $0)] }

    private static func reader(_ role: TeamRoleTag) -> VaultKeyReader {
        VaultKeyReader(vaultName: "Production", role: role, owner: role == .owner ? you : mina)
    }

    @Test("Every state names the vault, promises nothing the core doesn't, and fits the app's writing", arguments: [
        TeamRoleTag.owner, .admin, .editor, .member
    ])
    func everyStateHasASentence(role: TeamRoleTag) {
        for state in Self.states {
            let note = VaultText.note(state, for: Self.reader(role))
            guard state != .held(newcomersWait: nil) else {
                #expect(note == nil)
                continue
            }
            let text = note?.fullText ?? ""
            #expect(text.contains("Production"), "\(state)")
            for unwanted in ["by itself", "automatically", "\u{2014}", "\u{00B7}", "  "] {
                #expect(!text.contains(unwanted), "\(state): \(text)")
            }
            #expect(text.hasSuffix("."), "\(state): \(text)")
        }
    }

    @Test("What the person can do about the key here is one button, and only for the one who can do it")
    func actions() {
        func action(_ state: VaultKeyInfo, _ role: TeamRoleTag) -> VaultKeyAction? {
            VaultText.note(state, for: Self.reader(role))?.action
        }
        #expect(action(.noKey(by: Self.you), .admin) == .start)
        #expect(action(.noKey(by: Self.bo), .admin) == nil)
        #expect(action(.starting(wait: .compareOwner(owner: Self.mina)), .admin) == .compare(Self.mina))
        #expect(action(.starting(wait: .ownerKeysChanged(owner: Self.mina)), .admin) == .compare(Self.mina, keysChanged: true))
        #expect(action(.starting(wait: .ownerUnknown), .admin) == .start)
        #expect(action(.unconfirmed(ends: .confirm(person: Self.you, by: [Self.mina])), .editor) == .showMyWords)
        #expect(action(.held(newcomersWait: .confirm(person: Self.mina, by: [Self.you])), .admin) == .compare(Self.mina))
        #expect(action(.unconfirmed(ends: .confirm(person: Self.mina, by: [Self.bo])), .editor) == nil)
        #expect(action(.unconfirmed(ends: .compare(with: Self.bo)), .owner) == .compare(Self.bo))
        #expect(action(.unconfirmed(ends: .compare(with: Self.bo)), .admin) == nil)
        #expect(action(.unconfirmed(ends: .compare(with: Self.you)), .editor) == .showMyWords)
        #expect(action(.unconfirmed(ends: .confirmFirst(people: [Self.bo, Self.ana])), .admin) == nil)
        #expect(action(.unconfirmed(ends: .keyLost), .owner) == nil)
    }

    @Test("An end only the Owner can bring says “Give” to the Owner and names the Owner to anyone else")
    func ownersEnds() {
        let end = VaultKeyInfo.unconfirmed(ends: .makeAdmin(people: [Self.bo], otherwise: .addBack(person: Self.ana)))
        let owner = VaultText.note(end, for: Self.reader(.owner))?.fullText ?? ""
        let editor = VaultText.note(end, for: Self.reader(.editor))?.fullText ?? ""
        #expect(owner.contains("Give “Can manage” to Bo"))
        #expect(owner.contains("add Ana to it again"))
        #expect(editor.contains("Mina has to give “Can manage” to Bo"))
        #expect(editor.contains("Mina has to add Ana to it again"))
    }

    @Test("A newer key that waits for a comparison says changes wait and nothing is lost, not that the vault never opened")
    func newestKeyWaits() {
        for state in [VaultKeyInfo.keysChanged(person: Self.ana), .wordsDiffer(person: Self.ana)] {
            let text = VaultText.note(state, for: Self.reader(.editor))?.fullText ?? ""
            #expect(text.contains("newest key of “Production”"))
            #expect(text.contains("your own changes wait on this Mac. Nothing is lost."))
            #expect(!text.contains("can't open"))
        }
    }

    @Test("Deleting comes after the people who may have the key, and asks to check first where one of them used it")
    func deletingIsTheLastResort() {
        func text(_ people: [VaultPersonInfo], _ otherwise: VaultKeyElseInfo, _ role: TeamRoleTag = .owner) -> String {
            VaultText.note(.refused(ends: .holderSigns(people: people, otherwise: otherwise)), for: Self.reader(role))?.fullText ?? ""
        }
        let given = text([Self.bo], .delete)
        #expect(given.contains("sync twice on a computer of Bo. Then you can compare words"))
        #expect(given.hasSuffix("If none of their computers or yours can open the vault, you can only delete it."))

        let used = text([Self.bo], .deleteOnceRefused, .editor)
        #expect(used.contains("If none of their computers or yours can open the vault, Mina can only delete it."))
        #expect(used.hasSuffix("One of these computers could open it before, so check them all first."))

        let own = text([Self.you], .deleteOnceRefused)
        #expect(own.contains("Another of your computers may have the key, so open TablePro there first. If none"))
        #expect(own.contains("If none of your computers can open the vault"))
        #expect(!own.contains("sync twice"))
        #expect(text([Self.you, Self.bo], .delete).contains("on another of your computers or a computer of Bo."))
        #expect(text([Self.bo, Self.you], .delete).contains("on a computer of Bo or another of yours."))
    }

    @Test("Words that never match end with a removal, or with a new recovery key for the Owner, who can't be removed")
    func wordsThatNeverMatch() {
        func text(_ person: VaultPersonInfo, _ role: TeamRoleTag) -> String {
            VaultText.note(.unconfirmed(ends: .settleAlert(person: person)), for: Self.reader(role))?.fullText ?? ""
        }
        #expect(text(Self.ana, .admin).contains("remove them from the vault"))
        #expect(text(Self.ana, .editor).contains("someone with “Can manage” has to remove them"))
        #expect(text(Self.mina, .admin).contains("replace their recovery key"))
        #expect(!text(Self.mina, .admin).contains("remove"))
    }

    @Test("Nobody is told to take out someone who is gone, or someone who may be the Owner")
    func wordsOfSomeoneGone() {
        func text(_ reader: VaultKeyReader) -> String {
            VaultText.note(.unconfirmed(ends: .settleAlert(person: Self.ana)), for: reader)?.fullText ?? ""
        }
        var reader = Self.reader(.admin)
        reader.absence = .team
        #expect(text(reader).contains("Ana is no longer in the team"))
        #expect(!text(reader).contains("never match"))

        let unknown = text(VaultKeyReader(vaultName: "Production", role: .admin))
        #expect(unknown.contains("First compare Ana's words"))
        #expect(!unknown.contains("never match"))
    }

    @Test("Leaving says what goes, what stays, what was never sent, and that the last key goes with its only holder")
    func leaving() {
        let plain = VaultText.leaving(vault: "Production", unsent: 0, isOnlyHolder: false)
        #expect(plain.title == "Leave “Production”?")
        #expect(plain.message.contains("leave your lists now and your other devices at their next sync"))
        #expect(plain.message.contains("Someone with “Can manage” has to add you again"))
        #expect(!plain.message.contains("lost"))

        let last = VaultText.leaving(vault: "Production", unsent: 2, isOnlyHolder: true)
        #expect(last.message.contains("nobody can ever open"))
        #expect(last.message.contains("2 changes you made here weren't sent. They stay on this Mac until you discard them"))
        #expect(last.message.contains("Settings > Account > Teams"))
        #expect(!last.message.contains("lost"))
        #expect(!last.message.contains("add you again"))
    }

    @Test("Deleting says it takes everything from everyone, and that databases and personal lists stay")
    func deletion() {
        let used = VaultText.deletion(vault: "Production", isUsed: true, unsent: 2).message
        #expect(used.contains("2 changes you made here weren't sent"))
        #expect(used.contains("for everyone in it"))
        #expect(used.contains("Nobody can restore them"))
        #expect(used.contains("The databases stay"))
        let unused = VaultText.deletion(vault: "Production", isUsed: false, unsent: 0).message
        #expect(unused.contains("Nothing was shared in it yet"))
        #expect(!unused.contains("stay on this Mac"))
        #expect(VaultText.deletion(vault: "Production", isUsed: true, unsent: nil).message.contains("may not have been sent yet"))
    }

    @Test("Kept changes say where they were for and what can't be copied, and discarding says what stays")
    func keptEdits() {
        func kept(_ name: String?, _ kinds: [TeamLibraryKindTag]) -> TeamLibraryKeptEdits {
            TeamLibraryKeptEdits(id: "v", name: name, changes: kinds.map {
                .init(item: TeamLibraryItemRef(kind: $0, id: "i"), name: "Orders", isDeletion: false)
            })
        }
        #expect(VaultText.keptTitle(kept("Production", [.query])) == "Changes Not Sent to “Production”")
        #expect(VaultText.keptTitle(kept(nil, [.query])) == "Changes That Weren't Sent")
        #expect(!VaultText.keptFooter(kept(nil, [.query])).contains("can't be copied"))
        #expect(VaultText.keptFooter(kept(nil, [.query])).contains("If someone adds you again, they're sent."))
        #expect(VaultText.keptFooter(kept(nil, [.query, .connection])).contains("connections and their passwords can't be copied"))
        #expect(VaultText.discarding(kept(nil, [.query]), isCopied: false).title == "Discard 1 Change?")
        let copied = VaultText.discarding(kept(nil, [.query, .connection]), isCopied: true)
        #expect(copied.title == "Discard 2 Changes?")
        #expect(copied.message.contains("Nobody else has the other changes"))
        #expect(VaultText.discarding(kept(nil, [.query]), isCopied: true).message == "The copies in My Queries stay.")
    }

    @Test("Removing someone promises nothing before the key has changed")
    func removal() {
        let message = VaultText.removal(of: "Ana", from: "Production").message
        #expect(message.contains("Until its key has changed, they may still read what's new"))
        #expect(!message.contains("no longer"))
    }

    @Test("Without the key here, removing says everything may be lost for everyone, and who can still confirm this person")
    func riskyRemoval() {
        func message(_ confirmers: [VaultPersonInfo]) -> String {
            VaultText.riskyRemoval(of: TeamVaultFixtures.ana, from: "Production", VaultRemovalRisk(confirmers: confirmers)).message
        }
        let named = message([TeamVaultFixtures.mina, TeamVaultFixtures.ana])
        #expect(named.contains("lost for everyone"))
        #expect(named.contains("If Ana is the last person who has it"))
        #expect(named.contains("Mina or Ana can still confirm you. Get the key that way first, then remove Ana."))
        #expect(message([TeamVaultFixtures.you]).contains("Another of your computers may have the key"))
        #expect(message([]).contains("nobody who can still confirm you"))
        #expect([named, message([TeamVaultFixtures.you]), message([])].allSatisfy { !$0.contains("  ") })
    }

    @Test("Someone without a seat reads as having no access, with the role that waits for them")
    func noSeat() {
        let ana = TeamVaultFixtures.member(TeamVaultFixtures.ana, .editor, hasSeat: false)
        #expect(VaultText.permission(of: ana) == "No access")
        #expect(VaultText.status(of: ana, keys: nil, teamName: "Acme", vaultHasKey: false, readerOpensIt: true)?.contains("With a seat they have “Can edit” again") == true)
        #expect(VaultText.permission(of: TeamVaultFixtures.member(TeamVaultFixtures.ana, .editor)) == "Can edit")
    }

    @Test("Who makes a vault reads who else can open it, and what is lost if they leave before that")
    func onlyHolder() {
        let member = VaultText.onlyHolderNote(owner: TeamVaultFixtures.mina)
        #expect(member.hasPrefix("Mina owns the team and can open this vault too."))
        #expect(member.contains("If you leave before that, everything in it is lost."))
        #expect(VaultText.onlyHolderNote(owner: TeamVaultFixtures.you).contains("your recovery key"))
    }

    @Test("Who makes a vault in a team whose Owner the list doesn't name reads that its key waits for that", arguments: [
        nil, VaultPersonInfo(account: "mina", name: nil, email: nil, isSelf: false),
    ])
    func unnamedOwner(owner: VaultPersonInfo?) {
        let note = VaultText.onlyHolderNote(owner: owner)
        #expect(note.hasPrefix("This Mac can't tell who owns the team"))
        #expect(note.contains("Once their name shows under People, create its key there."))
    }

    @Test("An Owner who has keys is never said to have set up none, whatever the server lists")
    func ownersKeysOnTheWay() {
        func status(hasKeys: Bool, onTheWay: Bool, _ keys: MemberKeyStatusTag? = nil) -> String? {
            VaultText.status(
                of: TeamVaultFixtures.member(TeamVaultFixtures.mina, .owner, hasKeys: hasKeys),
                keys: keys.map { TeamKeysFixtures.member("mina", name: "Mina", role: .owner, status: $0) },
                teamName: "Acme",
                vaultHasKey: true,
                readerOpensIt: false,
                keysOnTheWay: onTheWay
            )
        }
        #expect(status(hasKeys: false, onTheWay: true) == "Their newest keys aren't here yet")
        #expect(status(hasKeys: true, onTheWay: true, .noKeys) == "Their newest keys aren't here yet")
        #expect(status(hasKeys: true, onTheWay: true) == nil)
        #expect(status(hasKeys: false, onTheWay: false) == "Hasn't set up their keys")
    }

    @Test("Your own row speaks to you")
    func ownStatus() {
        func status(hasSeat: Bool = true, _ status: MemberKeyStatusTag) -> String? {
            let you = TeamVaultFixtures.you
            let keys = TeamMemberKeys(
                account: you.account, name: you.name, email: you.email, isYou: true, role: .editor, status: status, isHolder: false
            )
            return VaultText.status(
                of: TeamVaultFixtures.member(you, .editor, hasSeat: hasSeat),
                keys: keys,
                teamName: "Acme",
                vaultHasKey: true,
                readerOpensIt: false
            )
        }
        #expect(status(.awaitingConfirmation) == nil)
        #expect(status(.noKeys) == "You haven't set up your keys")
        #expect(status(hasSeat: false, .holder)?.contains("With a seat you have “Can edit” again") == true)
    }

    @Test("Who can't open the vault yet reads so under their name only for a reader who can, and nobody does while there is no key")
    func waitingMembers() {
        func status(_ status: MemberKeyStatusTag, readerOpensIt: Bool, vaultHasKey: Bool = true) -> String? {
            VaultText.status(
                of: TeamVaultFixtures.member(TeamVaultFixtures.ana, .editor),
                keys: TeamKeysFixtures.member(TeamKeysFixtures.ana, name: "Ana", status: status),
                teamName: "Acme",
                vaultHasKey: vaultHasKey,
                readerOpensIt: readerOpensIt
            )
        }
        #expect(status(.awaitingConfirmation, readerOpensIt: true) == "Can't open it until someone confirms them")
        #expect(status(.awaitingConfirmation, readerOpensIt: false) == nil)
        #expect(status(.noKeys, readerOpensIt: false) == "Hasn't set up their keys")
        #expect(status(.noKeys, readerOpensIt: false, vaultHasKey: false) == nil)
        #expect(status(.awaitingConfirmation, readerOpensIt: true, vaultHasKey: false) == nil)
    }

    @Test("A first vault without a key lets the Owner create it there, and tells everyone else who does")
    func firstVaultWithoutAKey() {
        let owner = VaultText.note(.noKeys(canCreate: true), for: Self.reader(.owner), firstVaultOf: "Acme")
        #expect(owner?.action == .createTeamKeys)
        #expect(owner?.fullText == "This vault has no key yet.")

        let editor = VaultText.note(.noKeys(canCreate: false), for: Self.reader(.editor), firstVaultOf: "Acme")
        #expect(editor?.fullText == "The owner hasn't made this vault's key yet.")
        #expect(editor?.action == nil)
        #expect(VaultText.note(.noHolderLeft(canRestart: true), for: Self.reader(.owner), firstVaultOf: "Acme")?.fullText
            .contains("Settings > Account > Teams") == true)
    }

    @Test("People without a name are told apart, and the page says why they have none")
    func unnamedPeople() {
        let one = VaultPersonInfo(account: "acct_01jbvh7pn9e3sv4bzq4rqk4aaa", name: nil, email: nil, isSelf: false)
        let two = VaultPersonInfo(account: "acct_01jbvh7pn9e3sv4bzq4rqk4bbb", name: nil, email: nil, isSelf: false)
        let you = VaultPersonInfo(account: "acct_01jbvh7pn9e3sv4bzq4rqk4ccc", name: nil, email: nil, isSelf: true)
        #expect(VaultText.name(one) == "Unknown person (QK4AAA)")
        #expect(VaultText.name(one) != VaultText.name(two))
        #expect(VaultText.title(you) == "You")

        let unnamed = TeamVaultFixtures.production(people: [TeamVaultFixtures.member(one, .owner), TeamVaultFixtures.member(you, .admin)])
        #expect(VaultText.peopleNote(of: unnamed).contains("couldn't read everyone's name"))
        #expect(!VaultText.peopleNote(of: TeamVaultFixtures.production()).contains("couldn't read everyone's name"))
        #expect(VaultText.peopleNote(of: TeamVaultFixtures.first()).contains("role in the team"))
    }

    @Test("Each refusal the server gives has a sentence of its own")
    func failures() async {
        let codes = [
            "sync.too_many_vaults", "sync.seat_required", "sync.person_needs_seat", "sync.feature_required",
            "sync.vault_owner_fixed", "sync.vault_role_required", "sync.first_vault", "sync.validation_failed", "sync.not_found",
        ]
        let texts = await MainActor.run { codes.compactMap { VaultText.failure(TeamKeysFixtures.failure($0), person: "Bo") } }
        #expect(Set(texts).count == codes.count)
        #expect(texts[2].hasPrefix("Bo "))
    }

    @Test("A key that stopped says why, from the vault's own key status")
    func stoppedReasons() {
        let reader = Self.reader(.admin)
        let bo = TeamKeysFixtures.member(TeamKeysFixtures.bo, name: "Bo", status: .awaitingConfirmation)
        let statuses: [TeamKeyStatus] = [
            .ended, .updateNeeded, .stoppedCatchUp(version: 2), .restoreWait, .restartHeld, .rotationDue, .rotationWaits(for: [bo]),
            .newestKeyWaits(TeamKeysFixtures.wait(for: TeamKeysFixtures.bo, name: "Bo")),
            .newestKeyWaits(TeamKeysFixtures.wait(for: TeamKeysFixtures.bo, name: "Bo", wordsDiffer: true)),
        ]
        let texts = statuses.compactMap { VaultText.note($0, for: reader, firstVaultOf: nil)?.fullText }
        #expect(Set(texts).count == statuses.count)
        #expect(texts.allSatisfy { $0.contains("Production") && !$0.contains("  ") })
        #expect(VaultText.note(.holder(version: 2), for: reader, firstVaultOf: nil) == nil)
    }
}
