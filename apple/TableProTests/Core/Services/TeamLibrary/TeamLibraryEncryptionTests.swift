//
//  TeamLibraryEncryptionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamLibraryEncryptionTests {
    private typealias F = TeamEncryptionFixtures
    private static let team = TeamLibraryFixture.team
    private static let challenge = TeamKeysFixtures.failure(
        "sync.step_up_required", sync: .stepUp(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)
    )

    private func fixture(
        _ status: TeamEncryptionStatus?,
        role: TeamRoleTag = .owner,
        problem: String? = nil
    ) async throws -> TeamLibraryFixture {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: role)])
        if let status {
            engine.encryption.update { $0.statuses[Self.team] = status }
        }
        if let problem {
            engine.hold(statuses: [Self.scope(problem)])
        }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        return fixture
    }

    private static func scope(_ problem: String?) -> TeamScopeStatusInfo {
        TeamScopeStatusInfo(
            teamId: team, lastSyncedMs: 1_700_000_000_000, pullOnly: false, writeForbidden: false, problem: problem
        )
    }

    // MARK: - What each team says

    @Test("A team the core says nothing about claims nothing and waits for nothing")
    func unknownStateSaysNothing() async throws {
        let fixture = try await fixture(nil)

        #expect(fixture.library.encryption.isEmpty)
        #expect(fixture.library.waits.isEmpty)
    }

    @Test("A signed-out Mac shows no team's encryption")
    func signOutClearsTheState() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .waitingForConfirmation), role: .editor)
        #expect(fixture.library.waits.count == 1)

        await fixture.account.services.signOut()

        try await waitUntil { fixture.library.encryption.isEmpty }
        #expect(fixture.library.waits.isEmpty)
    }

    @Test("Each access an encrypted team can have reads as what the person waits for", arguments: [
        (TeamLibraryAccess.ready, nil),
        (.waitingForConfirmation, .notConfirmed),
        (.noTeamKey, .noTeamKey),
        (.noAccountKeys, .noAccountKeys),
        (.signInNeeded, .signInNeeded),
        (.approvalNeeded, .approvalNeeded),
        (.rotationDue, .rotationDue),
        (.restartHeld, .restartHeld),
        (.keyStopped(.restored), .keyStopped(.restored)),
        (.keyStopped(.needsConfirmation), .keyStopped(.needsConfirmation)),
        (.compareWords, .compareWords),
        (.keyEnded, .keyEnded),
        (.updateNeeded, .updateNeeded),
        (.rotationBlocked, .rotationBlocked),
    ] as [(TeamLibraryAccess, TeamLibraryWait.Reason?)])
    func accessReasons(access: TeamLibraryAccess, expected: TeamLibraryWait.Reason?) {
        #expect(TeamLibraryWait.reason(status: F.status(.sealed, access: access), role: .editor, problem: nil) == expected)
    }

    @Test("Each state reads as what the person waits for, and what hides the items comes first")
    func stateReasons() {
        let date = Date(timeIntervalSince1970: 1_800_000_000)
        func reason(_ status: TeamEncryptionStatus, _ role: TeamRoleTag = .editor) -> TeamLibraryWait.Reason? {
            TeamLibraryWait.reason(status: status, role: role, problem: nil)
        }

        #expect(reason(F.status(.undone)) == .undone)
        #expect(reason(F.status(.serverTooOld)) == .serverTooOld)
        #expect(reason(F.status(.undone, access: .waitingForConfirmation)) == .notConfirmed)
        #expect(reason(F.status(.undone, access: .rotationDue)) == .undone)
        #expect(reason(F.status(.sealed, access: nil)) == nil)
        #expect(reason(F.status(.sealing)) == nil)
        for role in [TeamRoleTag.owner, .admin, .editor, .member] {
            #expect(reason(F.status(.sealing, waiting: 3), role) == .itemsWaiting(3))
            #expect(reason(F.status(.sealed, waiting: 3), role) == .itemsInTheClear(3))
        }
        #expect(reason(F.status(.undone, access: .keyEnded)) == .undone)
        #expect(reason(F.status(.sealing, access: .waitingForConfirmation, waiting: 3)) == .notConfirmed)
        #expect(reason(F.status(.unavailable, access: .noTeamKey)) == nil)
        #expect(reason(F.status(.off(requiredAfter: nil), access: .waitingForConfirmation)) == nil)
        #expect(reason(F.status(.off(requiredAfter: date))) == nil)
        #expect(reason(F.status(.off(requiredAfter: date)), .owner) == .encryptionRequired(after: date))
    }

    @Test("The owner of an undone team is always sent to turn encryption on again", arguments: [
        TeamLibraryAccess.ready, .waitingForConfirmation, .noTeamKey, .noAccountKeys, .signInNeeded, .approvalNeeded,
        .rotationDue, .restartHeld, nil,
    ] as [TeamLibraryAccess?])
    func undoneOwner(access: TeamLibraryAccess?) {
        #expect(TeamLibraryWait.reason(status: F.status(.undone, access: access), role: .owner, problem: nil) == .undone)
    }

    @Test("A team whose last pass said it was undone shows that on its page before its state is read")
    func undoneFromTheProblem() async throws {
        let fixture = try await fixture(nil, problem: "sync.team_library.sealing_undone")

        #expect(fixture.library.encryption[Self.team]?.state == .undone)
        #expect(fixture.library.waits.map { $0.reason } == [.undone])
    }

    @Test("Once the team's state and access are read, an older problem says nothing more")
    func readStateWins() {
        #expect(TeamLibraryWait.reason(
            status: F.status(.sealed), role: .editor, problem: "sync.team_library.sealing_undone"
        ) == nil)
        #expect(TeamLibraryWait.reason(
            status: F.status(.sealed, access: nil), role: .editor, problem: "sync.team_library.rotation_due"
        ) == .rotationDue)
        #expect(TeamLibraryWait.reason(
            status: F.status(.sealing, access: nil, waiting: 3), role: .editor, problem: "sync.team_library.rotation_due"
        ) == .rotationDue)
    }

    @Test("Items still to be encrypted hide neither a failed sync nor what another team waits for")
    func waitingItemsYield() async throws {
        let fixture = try await fixture(F.status(.sealing, waiting: 3), role: .editor, problem: "sync.network")
        #expect(fixture.library.waits.map { $0.reason } == [.itemsWaiting(3)])
        #expect(fixture.library.status == .failed(TeamLibraryFailure(code: "sync.network")))

        let waits = TeamLibrary.waits(
            teams: ["a", "b"].map { TeamLibraryTeamInfo(teamId: $0, name: $0, role: .editor, canWrite: true, items: []) },
            statuses: [],
            encryption: ["a": F.status(.sealed, waiting: 1), "b": F.status(.undone)]
        )
        #expect(waits.map { $0.teamID } == ["b", "a"])
    }

    @Test("A pass's problem says the same before the team's state is known", arguments: [
        ("sync.team_library.not_confirmed", .notConfirmed),
        ("sync.team_library.no_team_key", .noTeamKey),
        ("sync.team_library.rotation_due", .rotationDue),
        ("sync.team_library.key_stopped", .keyStopped(.unknown)),
        ("sync.team_library.key_ended", .keyEnded),
        ("sync.team_library.update_needed", .updateNeeded),
        ("sync.team_library.sealing_undone", .undone),
        ("sync.server_too_old", .serverTooOld),
        ("sync.device_not_approved", .approvalNeeded),
        ("sync.network", nil),
    ] as [(String, TeamLibraryWait.Reason?)])
    func problemReasons(code: String, expected: TeamLibraryWait.Reason?) {
        #expect(TeamLibraryWait.reason(status: .unknown, role: .editor, problem: code) == expected)
    }

    @Test("What a team waits for shows as its own notice, not as a failed sync")
    func waitIsNoFailedSync() async throws {
        let fixture = try await fixture(nil, role: .editor, problem: "sync.team_library.rotation_due")

        #expect(fixture.library.waits.map { $0.reason } == [.rotationDue])
        #expect(fixture.library.status == .synced(Date(timeIntervalSince1970: 1_700_000_000)))
    }

    @Test("A notice names its team and goes where it is settled")
    func waitNotices() {
        func notice(_ reason: TeamLibraryWait.Reason, _ role: TeamRoleTag = .editor) -> TeamLibraryWaitPresentation {
            TeamLibraryWaitPresentation(TeamLibraryWait(teamID: "t1", teamName: "Acme", role: role, reason: reason))
        }

        let unconfirmed = notice(.notConfirmed)
        #expect(unconfirmed.title == String(localized: "Waiting for an owner or admin to confirm you"))
        #expect(unconfirmed.detail.contains("Acme"))
        #expect(unconfirmed.action == .openTeam(id: "t1", name: "Acme"))
        #expect(notice(.signInNeeded).action == .signIn)
        #expect(notice(.approvalNeeded).action == .openEncryption)
        #expect(notice(.noAccountKeys).action == .openEncryption)
        #expect(notice(.rotationDue, .owner) == notice(.rotationDue))
        #expect(notice(.rotationDue).severity == .info)
        #expect(notice(.itemsWaiting(3)).severity == .info)
        #expect(notice(.itemsWaiting(3)).detail.contains("3"))
        #expect(notice(.itemsWaiting(3), .owner).detail != notice(.itemsWaiting(3)).detail)
        #expect(notice(.itemsWaiting(1)).detail == String(localized: "1 item shows once the owner's computer has encrypted it."))
        #expect(notice(.noTeamKey, .owner).detail != notice(.noTeamKey).detail)
        #expect(notice(.undone, .owner).detail != notice(.undone).detail)
        let named: [TeamLibraryWait.Reason] = [
            .noTeamKey, .noAccountKeys, .signInNeeded, .approvalNeeded, .rotationDue, .restartHeld, .undone, .serverTooOld,
            .itemsWaiting(3), .itemsInTheClear(3), .keyStopped(.restored), .compareWords, .keyEnded,
            .updateNeeded, .rotationBlocked,
        ]
        #expect(notice(.updateNeeded).action == .openTeam(id: "t1", name: "Acme"))
        #expect(notice(.rotationBlocked).action == .openTeam(id: "t1", name: "Acme"))
        #expect(notice(.rotationBlocked).detail != notice(.rotationDue).detail)
        for reason in named {
            #expect(notice(reason).title.contains("Acme"))
        }
    }

    @Test("A stopped key's notice says who can start it again, and never sends anyone to an admin after a restore")
    func keyStopNotices() {
        func notice(_ reason: TeamLibraryWait.Reason, _ role: TeamRoleTag = .editor) -> TeamLibraryWaitPresentation {
            TeamLibraryWaitPresentation(TeamLibraryWait(teamID: "t1", teamName: "Acme", role: role, reason: reason))
        }
        let details = [TeamKeyStop.restored, .needsConfirmation, .unknown].map { notice(.keyStopped($0)).detail }
        #expect(Set(details).count == 3)
        #expect(details[0] == String(
            localized: "The server was restored from a backup. Your changes go up once the computer that made the team's key opens TablePro online."
        ))
        #expect(notice(.keyEnded, .owner).detail != notice(.keyEnded).detail)
        #expect(notice(.keyEnded).severity == .warning)
    }

    @Test("Why a key stopped is read with the team, and says nothing of whom to ask while it can't be")
    func keyStopIsRead() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .editor)])
        engine.encryption.update {
            $0.statuses[Self.team] = F.status(.sealed, access: .keyStopped(.unknown))
            $0.keyStop = .restored
        }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        #expect(fixture.library.waits.map { $0.reason } == [.keyStopped(.restored)])

        engine.encryption.update { $0.failures["keyStop"] = TeamConflictFixture.failure("sync.network") }
        await fixture.library.refresh()
        #expect(fixture.library.waits.map { $0.reason } == [.keyStopped(.unknown)])
    }

    // MARK: - Publishing

    @Test("The owner's first publish to an encrypted team creates its keys, then publishes")
    func firstPublishCreatesKeys() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .noTeamKey))
        #expect(fixture.library.writableTeams.map { $0.createsKeys } == [true])

        let result = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(Self.team)
        )

        #expect(result == .published(1))
        #expect(fixture.engine.encryption.calls == [.createKeys])
        #expect(fixture.engine.connectionPublishes.count == 1)
        #expect(fixture.library.writableTeams.map { $0.createsKeys } == [false])
    }

    @Test("Creating the keys asks for one step-up, then the publish goes on")
    func firstPublishStepsUp() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .noTeamKey))
        fixture.engine.encryption.update { $0.createKeysRefusals = [Self.challenge] }

        let result = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(Self.team)
        )

        #expect(result == .published(1))
        #expect(fixture.stepUps.count == 1)
        #expect(fixture.engine.encryption.calls == [.createKeys, .createKeys])
    }

    @Test("Closing the browser's confirmation publishes nothing and says nothing")
    func cancelledFirstPublish() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .noTeamKey))
        fixture.engine.encryption.update { $0.createKeysRefusals = [Self.challenge] }
        fixture.stepUpFailure = .canceled

        await #expect(throws: TeamLibraryPublishError.canceled) {
            try await fixture.library.publishConnections(
                [DatabaseConnection(name: "Prod")],
                to: fixture.library.destination(Self.team)
            )
        }

        #expect(fixture.engine.connectionPublishes.isEmpty)
        #expect(TeamLibraryPublishOutcome.ended(by: .canceled) == .declined)
        #expect(TeamLibraryPublishOutcome.ended(by: .notWritable) == .failed(.notWritable))
    }

    @Test("An owner whose keys turn out to be missing is told to create them, not to ask the owner")
    func ownerIsToldToCreateKeys() async throws {
        let fixture = try await fixture(F.status(.sealed, access: nil))
        fixture.engine.encryption.update { $0.statuses[Self.team] = F.status(.sealed, access: .noTeamKey) }
        fixture.engine.answerPublishes(with: .success(
            TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: "sync.team_library.no_team_key")
        ))

        let result = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(Self.team)
        )

        #expect(result == .queued(.keysNotCreated))
        #expect(fixture.engine.encryption.calls.isEmpty)
    }

    @Test("An admin's publish creates no keys, and stays on this Mac")
    func adminCreatesNoKeys() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .noTeamKey), role: .admin)
        fixture.engine.answerPublishes(with: .success(
            TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: "sync.team_library.no_team_key")
        ))

        let result = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(Self.team)
        )

        #expect(result == .queued(.noTeamKey))
        #expect(fixture.engine.encryption.calls.isEmpty)
    }

    @Test("A team that isn't encrypted gets no keys from a publish")
    func plainTeamCreatesNoKeys() async throws {
        let fixture = try await fixture(F.status(.off(requiredAfter: nil)))

        _ = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(Self.team)
        )

        #expect(fixture.engine.encryption.calls.isEmpty)
    }

    @Test("Keys that can't be created publish nothing and say so")
    func failedKeysPublishNothing() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .noTeamKey))
        fixture.engine.encryption.update { $0.failures["createKeys"] = TeamConflictFixture.failure("keys.open") }

        await #expect(throws: TeamLibraryPublishError.failed(.keysNotCreated)) {
            try await fixture.library.publishConnections(
                [DatabaseConnection(name: "Prod")],
                to: fixture.library.destination(Self.team)
            )
        }

        #expect(fixture.engine.connectionPublishes.isEmpty)
    }

    @Test("Keys another of the owner's computers made at the same time do as well")
    func keysMadeElsewhereDo() async throws {
        let fixture = try await fixture(F.status(.sealed, access: .noTeamKey))
        fixture.engine.encryption.update { $0.failures["createKeys"] = TeamKeysFixtures.rejected("create_only") }

        let result = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(Self.team)
        )

        #expect(result == .published(1))
    }

    @Test("A publish to a team that isn't encrypted yet stores nothing and says what to turn on")
    func encryptionOffIsAFailure() async throws {
        let fixture = try await fixture(F.status(.off(requiredAfter: nil)))
        fixture.engine.answerPublishes(with: .failure(TeamConflictFixture.failure("sync.team_library.encryption_off")))

        await #expect(throws: TeamLibraryPublishError.failed(.encryptionOff)) {
            try await fixture.library.publishConnections(
                [DatabaseConnection(name: "Prod")],
                to: fixture.library.destination(Self.team)
            )
        }
    }

    @Test("Edits that wait for the team's encryption or keys are queued, never thrown away as refused", arguments: [
        "sync.team_library.no_team_key", "sync.team_library.not_confirmed", "sync.team_library.rotation_due",
        "sync.team_library.sealing_undone", "sync.server_too_old", "sync.device_not_approved",
        "sync.team_library.key_stopped", "sync.team_library.encryption_off", "sync.team_library.item_unreadable",
    ])
    func heldEditsAreQueued(code: String) throws {
        let failure = TeamLibraryFailure(code: code)
        let result = try TeamLibrary.result(of: TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: code))

        #expect(result == .queued(failure))
        #expect(failure != .refused)
        let message = try #require(TeamLibraryPublishing.message(for: result))
        #expect(message.text.hasPrefix(TeamLibraryPublishing.failureText(failure)))
        #expect(!message.isError)
    }

    @Test("An edit under an ended key is a failure, since it never goes up")
    func endedKeyPromisesNothing() {
        #expect(throws: TeamLibraryPublishError.failed(.keyEnded)) {
            try TeamLibrary.result(of: TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: "sync.team_library.key_ended"))
        }
    }

    @Test("The confirmation names the keys only when the publish creates them")
    func confirmationNamesTheKeys() {
        #expect(TeamLibraryPublishing.confirmation("Shared.", createsKeys: false) == "Shared.")
        let creating = TeamLibraryPublishing.confirmation("Shared.", createsKeys: true)
        #expect(creating.hasPrefix("Shared."))
        #expect(creating != "Shared.")
    }
}
