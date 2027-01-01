//
//  TeamKeysPresentationTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import Testing

@MainActor
struct TeamKeysPresentationTests {
    private typealias F = TeamKeysFixtures

    @Test("An ended team key and each stop cause outrank every other state")
    func endedAndStoppedComeFirst() {
        let owner = F.keysTeam(role: .owner)

        #expect(TeamKeysPresentation.status(F.snapshot(state: .ended, rotationDue: true), team: owner) == .ended)
        #expect(TeamKeysPresentation.status(F.snapshot(state: .stopped, stoppedCause: .restartHeld), team: owner) == .restartHeld)
        #expect(TeamKeysPresentation.status(F.snapshot(state: .stopped, stoppedCause: .restoreWait), team: owner) == .restoreWait)
        #expect(
            TeamKeysPresentation.status(F.snapshot(version: 7, state: .stopped, stoppedCause: .catchUp), team: owner)
                == .stoppedCatchUp(version: 7)
        )
        #expect(
            TeamKeysPresentation.status(F.snapshot(version: 7, state: .stopped, stoppedCause: nil), team: owner)
                == .stoppedCatchUp(version: 7)
        )
    }

    @Test("Only an owner creates a team's first keys")
    func onlyAnOwnerCreatesKeys() {
        let snapshot = F.snapshot(version: nil, holder: false)

        #expect(TeamKeysPresentation.status(snapshot, team: F.keysTeam(role: .owner)) == .noKeys(canCreate: true))
        #expect(TeamKeysPresentation.status(snapshot, team: F.keysTeam(role: .admin)) == .noKeys(canCreate: false))
    }

    // E2E O5: the web portal made the team after this Mac's last pass, so no version yet says nothing about its keys.
    @Test("An owner whose Mac has not read the team yet is offered no Create")
    func unreadRosterOffersNoCreate() {
        let unread = F.snapshot(version: nil, holder: false, members: [], rosterKnown: false)
        let read = F.snapshot(version: nil, holder: false, members: [F.member(F.you, isYou: true, role: .owner, status: .noKeys)])

        #expect(TeamKeysPresentation.status(unread, team: F.keysTeam(role: .owner)) == .readingKeys)
        #expect(TeamKeysPresentation.status(read, team: F.keysTeam(role: .owner)) == .noKeys(canCreate: true))
    }

    @Test("A team key only a newer TablePro reads asks for the update and offers no key action")
    func newerKeyAsksForTheUpdate() {
        let waiting = F.member(F.ana, status: .awaitingConfirmation)
        let newer = F.member(F.bo, status: .updateNeeded)
        let held = F.snapshot(members: [waiting], needsUpdate: true)
        let unread = F.snapshot(version: nil, holder: false, members: [], rosterKnown: false, needsUpdate: true)
        let current = F.snapshot(members: [waiting, newer])
        let owner = F.keysTeam(role: .owner)

        #expect(TeamKeysPresentation.status(held, team: owner) == .updateNeeded)
        #expect(TeamKeysPresentation.status(unread, team: owner) == .updateNeeded)
        #expect(TeamKeysPresentation.action(for: waiting, in: held, team: owner) == nil)
        #expect(TeamKeysPresentation.action(for: waiting, in: current, team: owner) == .confirm)
        #expect(TeamKeysPresentation.action(for: newer, in: current, team: owner) == nil)
        #expect(TeamKeysFailureText.message(code: "keys.suite") == TeamKeysFailureText.updateNeeded)
    }

    @Test("A stopped, held or ended team key shows before the update a newer one waits for")
    func alarmsShowBeforeTheUpdate() {
        let owner = F.keysTeam(role: .owner)
        let shown: [(TeamKeysSnapshot, TeamKeyStatus)] = [
            (F.snapshot(state: .ended, needsUpdate: true), .ended),
            (F.snapshot(state: .stopped, stoppedCause: .restartHeld, needsUpdate: true), .restartHeld),
            (F.snapshot(state: .stopped, stoppedCause: .restoreWait, needsUpdate: true), .restoreWait),
            (F.snapshot(state: .stopped, stoppedCause: .catchUp, needsUpdate: true), .stoppedCatchUp(version: 3)),
        ]
        for (snapshot, status) in shown {
            #expect(TeamKeysPresentation.status(snapshot, team: owner) == status)
        }
    }

    @Test("A newer key that waits for someone's words names them to everyone, in place of a key change, a restart or the first keys")
    func newestKeyWaitOutranksEveryKeyAction() {
        let wait = F.wait(for: F.bo, name: "Bo")
        let bo = F.member(F.bo, name: "Bo", status: .alert)
        let snapshots = [
            F.snapshot(newestKeyWait: wait),
            F.snapshot(rotationDue: true, members: [], newestKeyWait: wait),
            F.snapshot(rotationDue: true, members: [F.member(F.ana, status: .updateNeeded, isHolder: true)], newestKeyWait: wait),
            F.snapshot(holder: false, members: [bo], newestKeyWait: wait),
            F.snapshot(version: nil, holder: false, members: [], newestKeyWait: wait),
        ]
        for role in [TeamRoleTag.owner, .admin, .editor, .member] {
            for snapshot in snapshots {
                #expect(TeamKeysPresentation.status(snapshot, team: F.keysTeam(role: role)) == .newestKeyWaits(wait))
            }
        }
        let owner = F.keysTeam(role: .owner)
        #expect(TeamKeysPresentation.status(F.snapshot(needsUpdate: true, newestKeyWait: wait), team: owner) == .updateNeeded)
        #expect(
            TeamKeysPresentation.status(F.snapshot(state: .stopped, stoppedCause: .restartHeld, newestKeyWait: wait), team: owner)
                == .restartHeld
        )
    }

    @Test("While the newest key waits nobody is confirmed, nor a stopped device again, and comparing stays")
    func newestKeyWaitHidesConfirming() {
        let waiting = F.member(F.ana, status: .awaitingConfirmation)
        let bo = F.member(F.bo, status: .alert)
        let held = F.snapshot(newestKeyWait: F.wait(for: F.bo, name: "Bo"))

        for role in [TeamRoleTag.owner, .admin] {
            let team = F.keysTeam(role: role)
            #expect(TeamKeysPresentation.action(for: waiting, in: F.snapshot(), team: team) == .confirm)
            #expect(TeamKeysPresentation.action(for: waiting, in: held, team: team) == nil)
            #expect(TeamKeysPresentation.action(for: bo, in: held, team: team) == .compareKeyChange)
        }

        #expect(TeamKeysPresentation.canReconfirm(F.stoppedDevice(), in: F.snapshot()))
        #expect(!TeamKeysPresentation.canReconfirm(F.stoppedDevice(), in: held))
        #expect(!TeamKeysPresentation.canReconfirm(F.stoppedDevice(), in: F.snapshot(needsUpdate: true)))
        #expect(!TeamKeysPresentation.canReconfirm(F.stoppedDevice(canReconfirm: false), in: F.snapshot()))
    }

    @Test("The wait says whether keys changed or words didn't match, by name")
    func newestKeyWaitTexts() {
        #expect(
            TeamKeysPresentation.newestKeyWaitsText(F.wait(for: F.bo, name: "Bo"))
                == "The keys of Bo changed. Compare their words before this Mac uses the team's newest key."
        )
        #expect(
            TeamKeysPresentation.newestKeyWaitsText(F.wait(for: F.bo, name: "Bo", wordsDiffer: true)).hasPrefix("The words or keys of Bo")
        )
        #expect(TeamKeysPresentation.newestKeyWaitsText(F.wait(for: F.bo, name: nil)).contains(TeamMemberKeys.unnamed(F.bo)))
    }

    @Test("A due rotation names the holders whose newest keys this version can't read, and they still count as holders")
    func rotationWaitsForHoldersPastThisVersion() {
        let newer = F.member(F.bo, name: "Bo", status: .updateNeeded, isHolder: true)
        let unconfirmed = F.member(F.ana, name: "Ana", status: .updateNeeded)
        let owner = F.keysTeam(role: .owner)
        let due = F.snapshot(rotationDue: true, members: [newer, unconfirmed])
        let fine = F.snapshot(members: [newer, unconfirmed])
        let left = F.snapshot(holder: false, members: [newer])

        #expect(TeamKeysPresentation.status(due, team: owner) == .rotationWaits(for: [newer]))
        #expect(TeamKeysPresentation.status(fine, team: owner) == .holder(version: 3))
        #expect(TeamKeysPresentation.status(left, team: owner) == .awaitingConfirmation)
        #expect(TeamKeysPresentation.rotationWaitsText(for: [newer], managesKeys: true).contains("Bo"))
    }

    @Test("A due rotation names whom this Mac can't prove after a recovery, apart from members who never had the key")
    func rotationWaitsForMembersToConfirmAgain() {
        let bo = F.member(F.bo, name: "Bo", status: .awaitingConfirmation, isHolder: true)
        let newcomer = F.member(F.ana, name: "Ana", status: .awaitingConfirmation)
        let owner = F.keysTeam(role: .owner)
        let due = F.snapshot(rotationDue: true, members: [bo, newcomer])

        #expect(TeamKeysPresentation.status(due, team: owner) == .rotationWaits(for: [bo]))
        #expect(TeamKeysPresentation.action(for: bo, in: due, team: owner) == .confirm)
        let text = TeamKeysPresentation.rotationWaitsText(for: [bo], managesKeys: true)
        #expect(text.contains("Bo"))
        #expect(text.contains("compare the words"))
        #expect(!TeamKeysPresentation.rotationWaitsText(for: [bo], managesKeys: false).contains("Bo"))
    }

    @Test("With no holder on the roster only an owner is offered the restart")
    func noHolderLeftOffersTheOwnerARestart() {
        let snapshot = F.snapshot(holder: false, members: [
            F.member(F.you, isYou: true, role: .owner, status: .awaitingConfirmation),
            F.member(F.ana, status: .awaitingConfirmation),
        ])

        #expect(TeamKeysPresentation.status(snapshot, team: F.keysTeam(role: .owner)) == .noHolderLeft(canRestart: true))
        #expect(TeamKeysPresentation.status(snapshot, team: F.keysTeam(role: .admin)) == .noHolderLeft(canRestart: false))
    }

    // E2E W12: an approval brought the version before this Mac read who holds it, so no one on the roster reads as a
    // holder yet, and Start Over then would replace a key the account holds.
    @Test("An owner whose Mac has not read who holds the key is offered no restart")
    func unreadHoldersOfferNoRestart() {
        let members = [F.member(F.you, isYou: true, role: .owner, status: .awaitingConfirmation)]
        let unread = F.snapshot(holder: false, members: members, holdersKnown: false)
        let read = F.snapshot(holder: false, members: members)

        #expect(TeamKeysPresentation.status(unread, team: F.keysTeam(role: .owner)) == .readingKeys)
        #expect(TeamKeysPresentation.status(read, team: F.keysTeam(role: .owner)) == .noHolderLeft(canRestart: true))
    }

    @Test("A Mac that holds no version while a teammate does waits to be confirmed")
    func waitsForConfirmationWhileATeammateHolds() {
        let snapshot = F.snapshot(holder: false, members: [
            F.member(F.you, isYou: true, status: .awaitingConfirmation),
            F.member(F.ana, role: .owner, status: .holder),
        ])

        #expect(TeamKeysPresentation.status(snapshot, team: F.keysTeam(role: .member)) == .awaitingConfirmation)
    }

    @Test("A Mac waiting while it is the team's only owner or admin and a teammate holds the key is told to make an admin")
    func waitsForAnotherAdminWhenItIsTheOnlyConfirmer() {
        let members = [
            F.member(F.you, isYou: true, role: .owner, status: .awaitingConfirmation),
            F.member(F.ana, role: .editor, status: .holder),
        ]
        let waiting = F.snapshot(holder: false, members: members, soleConfirmer: true)
        let holding = F.snapshot(version: 4, soleConfirmer: true)

        #expect(TeamKeysPresentation.status(waiting, team: F.keysTeam(role: .owner)) == .awaitingAnotherAdmin)
        #expect(TeamKeysPresentation.status(holding, team: F.keysTeam(role: .owner)) == .holder(version: 4))
    }

    @Test("A holder sees the version, or that a rotation is due")
    func holderStates() {
        #expect(TeamKeysPresentation.status(F.snapshot(version: 4), team: F.keysTeam(role: .member)) == .holder(version: 4))
        #expect(TeamKeysPresentation.status(F.snapshot(rotationDue: true), team: F.keysTeam(role: .member)) == .rotationDue)
    }

    @Test("Confirm is offered to an owner or admin holding the current version, never to an editor or a stopped Mac")
    func confirmNeedsAManagerHoldingTheKey() {
        let ana = F.member(F.ana, status: .awaitingConfirmation)

        #expect(TeamKeysPresentation.action(for: ana, in: F.snapshot(), team: F.keysTeam(role: .admin)) == .confirm)
        #expect(TeamKeysPresentation.action(for: ana, in: F.snapshot(), team: F.keysTeam(role: .owner)) == .confirm)
        #expect(TeamKeysPresentation.action(for: ana, in: F.snapshot(), team: F.keysTeam(role: .editor)) == nil)
        #expect(TeamKeysPresentation.action(for: ana, in: F.snapshot(holder: false), team: F.keysTeam(role: .admin)) == nil)
        #expect(
            TeamKeysPresentation.action(
                for: ana,
                in: F.snapshot(state: .stopped, stoppedCause: .catchUp),
                team: F.keysTeam(role: .admin)
            ) == nil
        )
    }

    @Test("Anyone compares a key change, and no row offers an action on this account")
    func keyChangeForEveryoneButYourself() {
        let bo = F.member(F.bo, status: .alert)
        let you = F.member(F.you, isYou: true, status: .alert)

        #expect(TeamKeysPresentation.action(for: bo, in: F.snapshot(), team: F.keysTeam(role: .member)) == .compareKeyChange)
        #expect(TeamKeysPresentation.action(for: you, in: F.snapshot(), team: F.keysTeam(role: .owner)) == nil)
        #expect(TeamKeysPresentation.action(for: F.member(F.bo, status: .holder), in: F.snapshot(), team: F.keysTeam(role: .owner)) == nil)
    }

    @Test("Anyone compares again after words that didn't match, and the row says so")
    func wordsThatDifferedAreComparedAgain() {
        let bo = F.member(F.bo, status: .wordsDiffer)

        #expect(TeamKeysPresentation.action(for: bo, in: F.snapshot(), team: F.keysTeam(role: .member)) == .compareAgain)
        #expect(TeamKeysPresentation.action(for: bo, in: F.snapshot(), team: F.keysTeam(role: .admin)) == .compareAgain)
        #expect(TeamKeysPresentation.statusText(of: bo) != TeamKeysPresentation.statusText(of: F.member(F.bo, status: .alert)))
    }

    @Test("A restart lists the members who could take a wrap, never this account, one with no keys or one under an alert")
    func restartCandidates() {
        let cy = "3E8F7D4B-9C4A-4F7B-8D3E-6B4A5F6E7D84"
        let di = "4F9A8E5C-AD5B-4A8C-9E4F-7C5B6A7F8E95"
        let snapshot = F.snapshot(members: [
            F.member(F.you, isYou: true, role: .owner, status: .awaitingConfirmation),
            F.member(F.ana, status: .awaitingConfirmation),
            F.member(F.bo, status: .noKeys),
            F.member(cy, status: .alert),
            F.member(di, status: .wordsDiffer),
        ])

        #expect(TeamKeysPresentation.restartCandidates(snapshot).map { $0.account } == [F.ana])
        #expect(TeamKeysPresentation.restartWaitsForKeyChange(snapshot).map { $0.account } == [cy])
        #expect(TeamKeysPresentation.restartWaitsForWords(snapshot).map { $0.account } == [di])
    }

    @Test("Notices show for this team and its members only, by name, with the action each asks for")
    func noticesForThisTeam() {
        let notices = TeamKeysPresentation.notices(
            [
                F.notice("1", .keysChanged(account: F.bo)),
                F.notice("2", .keysChanged(account: "9F9F9F9F-0000-4000-8000-000000000000")),
                F.notice("3", .restartHeld(team: F.teamID, signer: F.ana)),
                F.notice("4", .teamKeyRestarted(team: "team_other")),
                F.notice("5", .locked(cause: .deviceRemoved)),
                F.notice("6", .recoveryKeyReplaced(account: F.ana)),
                F.notice("7", .conflict(scope: F.teamID)),
            ],
            team: F.keysTeam(role: .member),
            snapshot: F.snapshot()
        )

        #expect(notices.map { $0.id } == ["1", "3", "6", "7"])
        #expect(notices[0].text.contains("Bo"))
        #expect(notices[0].action == .compareKeyChange(account: F.bo))
        #expect(notices[1].text.contains("Ana"))
        #expect(notices[1].action == .compareRestart)
        #expect(notices[3].severity == .error)
    }

    @Test("A vault's page names the vault's key, and leaves out what the key's own note says")
    func noticesForAVault() {
        let notices = TeamKeysPresentation.notices(
            [
                F.notice("1", .supersededWrap(team: F.teamID)),
                F.notice("2", .restartHeld(team: F.teamID, signer: F.ana)),
                F.notice("3", .teamKeyRestarted(team: F.teamID)),
                F.notice("4", .conflict(scope: F.teamID)),
            ],
            team: TeamKeysTeam(id: F.teamID, name: "Production", role: .admin, vaultOf: "Acme"),
            snapshot: F.snapshot()
        )

        #expect(notices.map { $0.id } == ["1", "3"])
        #expect(notices.allSatisfy { $0.text.contains("the vault's key") || $0.text.contains("The vault's key") })
    }

    @Test("A restart by an account the roster does not name says so instead of a name")
    func restartBySomeoneOffTheRoster() {
        let notices = TeamKeysPresentation.notices(
            [F.notice("1", .restartHeld(team: F.teamID, signer: "9F9F9F9F-0000-4000-8000-000000000000"))],
            team: F.keysTeam(role: .member),
            snapshot: F.snapshot()
        )

        #expect(notices.map { $0.text } == [TeamKeysPresentation.restartHeldText(signer: nil)])
        #expect(!notices[0].text.contains("9F9F9F9F"))
    }

    @Test("A code mismatch stands through photos with no code, and only a match lifts it")
    func mismatchIsSticky() {
        #expect(TeamCodeComparison.settled(after: .differs, reading: .unreadable) == .differs)
        #expect(TeamCodeComparison.settled(after: .differs, reading: .matches) == .matches)
        #expect(TeamCodeComparison.settled(after: .matches, reading: .differs) == .differs)
        #expect(TeamCodeComparison.settled(after: .differs, reading: .own) == .differs)
        #expect(TeamCodeComparison.settled(after: .differs, reading: .someoneElse(account: F.bo)) == .differs)
        #expect(TeamCodeComparison.settled(after: nil, reading: .own) == .own)
        #expect(TeamCodeComparison.settled(after: nil, reading: .unreadable) == .unreadable)
        #expect(TeamCodeComparison.settled(after: .matches, reading: .unreadable) == .unreadable)
    }

    @Test("After someone else's code only a code that matches lets the person confirm")
    func anothersCodeKeepsConfirmOff() {
        let bos = TeamCodeComparison.someoneElse(account: F.bo)
        for blocks in [TeamCodeComparison.own, bos, .differs] {
            #expect(!blocks.allowsConfirming)
            #expect(!TeamCodeComparison.settled(after: blocks, reading: .unreadable).allowsConfirming)
            #expect(TeamCodeComparison.settled(after: blocks, reading: .matches).allowsConfirming)
        }
        #expect(TeamCodeComparison.settled(after: bos, reading: .own) == .own)
        #expect(TeamCodeComparison.settled(after: bos, reading: .differs) == .differs)
        #expect(TeamCodeComparison.unreadable.allowsConfirming)
    }

    @Test("Each secret kind a team envelope carries reads by its name, a driver's own by that driver's label")
    func credentialsToRotate() {
        #expect(TeamKeysPresentation.secretName("ssh_password") { _ in nil } == String(localized: "SSH password"))
        #expect(TeamKeysPresentation.secretName("ssh_totp_secret") { _ in nil } == String(localized: "SSH one-time code secret"))
        #expect(TeamKeysPresentation.secretName("plugin.awsSecretKey") { $0 == "awsSecretKey" ? "Secret Access Key" : nil } == "Secret Access Key")
        #expect(TeamKeysPresentation.secretName("plugin.other") { _ in nil } == String(localized: "Secret"))
    }

    @Test("A person with no name or email reads as unknown, told apart by the end of their account id and never by the whole of it")
    func noRawIds() {
        let member = F.member(F.ana, status: .holder)

        #expect(member.displayName == "Unknown person (3B4A51)")
        #expect(member.displayName != F.member(F.bo, status: .holder).displayName)
        #expect(!TeamKeysPresentation.memberTitle(member).contains(F.ana))
    }

    @Test("A key change this version can't finish says to update TablePro, where it fails and in the notice")
    func rotationBlockedSaysToUpdate() {
        let wait = TeamLibraryWait(teamID: "t1", teamName: "Acme", role: .editor, reason: .rotationBlocked)

        for text in [
            TeamKeysFailureText.message(code: "sync.team_library.rotation_blocked"),
            TeamLibraryWaitPresentation(wait).detail,
        ] {
            #expect(text.contains("Update TablePro."))
        }
    }

    @Test("Each reason a query move waits, stops or came back has words of its own")
    func queryMoveWords() {
        let codes = [
            "sync.update_needed", "sync.account_choice", "sync.team_library.update_needed", "sync.team_library.rotation_blocked",
            "sync.team_library.only_on_this_computer", "sync.team_library.not_in_icloud",
            "sync.team_library.my_queries_not_synced", "sync.team_library.came_back", "sync.team_library.item_gone",
            "sync.team_library.item_differs", "sync.team_library.malformed",
            "sync.team_library.still_moving", "sync.team_library.in_conflict", "sync.team_library.needs_approval", "sync.locked",
            "sync.team_library.key_stopped",
        ]
        let words = Set(codes.map { TeamKeysFailureText.message(code: $0) })

        #expect(words.count == codes.count)
        #expect(!words.contains(TeamKeysFailureText.message(code: "sync.cancelled")))
    }

    @Test("Failures read by the server's code, a step-up the person closed shows nothing")
    func failureWords() {
        #expect(TeamKeysFailureText.message(F.rejected("create_only")) == TeamKeysFailureText.rejected("create_only"))
        #expect(TeamKeysFailureText.message(F.failure("sync.typed_back_wrong")) == TeamKeysFailureText.message(code: "sync.typed_back_wrong"))
        #expect(TeamKeysFailureText.message(F.failure("keys.kid")) == TeamKeysFailureText.message(code: "keys.signature"))
        #expect(
            TeamKeysFailureText.message(F.failure("sync.team_not_read"))
                == String(localized: "This Mac is still reading the team from the server. Try again in a moment.")
        )
        #expect(TeamKeysFailureText.message(CoreError.Cancelled) == nil)
        #expect(TeamKeysFailureText.message(AccountError.canceled) == nil)
    }

    @Test("Someone taken out is never told of a key, and out of the team of no page to find their words on")
    func textsOfSomeoneTakenOut() {
        var member = TeamKeysFixtures.member(TeamKeysFixtures.ana, name: "Ana", status: .wordsDiffer)
        #expect(TeamKeysPresentation.differedText(member).contains("won't give them a team key"))
        #expect(TeamKeysPresentation.compareInstructions(member, page: "Acme").contains("Teams > Acme"))
        #expect(TeamKeysPresentation.mismatchText(member).contains("won't give them the key"))

        member.absence = .vault
        #expect(TeamKeysPresentation.compareInstructions(member, page: "Acme").contains("Teams > Acme"))
        member.absence = .team
        #expect(!TeamKeysPresentation.differedText(member).contains("key until"))
        #expect(!TeamKeysPresentation.compareInstructions(member, page: "Acme").contains("Acme"))
        #expect(!TeamKeysPresentation.mismatchText(member).contains("give them"))
        #expect(!TeamKeysPresentation.mismatchTitle(member).contains("Confirm"))
    }
}
