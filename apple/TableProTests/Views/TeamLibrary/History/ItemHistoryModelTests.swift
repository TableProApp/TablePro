//
//  ItemHistoryModelTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@Suite("Item history")
@MainActor
struct ItemHistoryModelTests {
    private static let stepUp = TeamKeysFixtures.failure(
        "sync.step_up_required", sync: .stepUp(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)
    )
    private let now = ItemHistoryFixture.queryItem("select 2")
    private let old = ItemHistoryFixture.queryItem("select 1")

    private func fixture(
        canWrite: Bool = true,
        access: ItemHistoryAccessTag = .available(canRestore: true, canClear: true, canClearVault: true)
    ) async throws -> TeamLibraryFixture {
        let fixture = try await TeamLibraryFixture(
            engine: FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(canWrite: canWrite, items: [now])])
        )
        fixture.engine.versionBook.update {
            $0.access = access
            $0.info = ItemHistoryFixture.info(
                now,
                versions: [ItemHistoryFixture.version(2, now), ItemHistoryFixture.version(1, old)]
            )
        }
        fixture.library.start()
        try await waitUntil { fixture.library.isContentCurrent && !fixture.library.history.isEmpty }
        return fixture
    }

    private func model(_ fixture: TeamLibraryFixture, waiting: [RecordApprovalInfo] = []) -> ItemHistoryModel {
        ItemHistoryModel(
            target: fixture.library.historyTarget(ItemHistoryFixture.query, in: TeamLibraryFixture.team, name: "Orders"),
            library: fixture.library,
            lookup: .none,
            readApprovals: { waiting }
        )
    }

    private func version(_ number: UInt64, in model: ItemHistoryModel) throws -> ItemVersionInfo {
        try #require(model.versions.first { $0.version == number })
    }

    private func question(_ number: UInt64, in model: ItemHistoryModel) throws -> RestoreQuestion {
        try #require(model.question(about: try version(number, in: model)))
    }

    private func restored(_ fixture: TeamLibraryFixture) -> Bool {
        fixture.engine.versionBook.calls.contains { if case .restore = $0 { true } else { false } }
    }

    @Test("Nothing of it is offered where the server keeps no versions, or none has answered yet")
    func accessGates() async throws {
        let none = try await fixture(access: .unavailable)
        let unknown = try await fixture(access: .unknown)

        #expect(none.library.historyVaultIDs.isEmpty)
        #expect(!none.library.mayHaveHistory)
        #expect(unknown.library.historyVaultIDs.isEmpty)
        #expect(unknown.library.mayHaveHistory)
    }

    @Test("An account that can't write the vault sees its versions and restores none")
    func readerRestoresNothing() async throws {
        let fixture = try await fixture(canWrite: false)
        let model = model(fixture)
        await model.load()

        #expect(model.versions.count == 2)
        #expect(model.access?.canRestore == false)
        #expect(!model.canRestore(try version(1, in: model)))
    }

    @Test("It opens on the newest version that differs, and the one the vault has can't be restored")
    func opensOnADifference() async throws {
        let model = model(try await fixture())
        await model.load()

        #expect(model.selection == 1)
        #expect(!model.canRestore(try version(2, in: model)))
        #expect(model.canRestore(try version(1, in: model)))
    }

    @Test("A restore sends the version as it was shown, says it went through and reads again")
    func restores() async throws {
        let fixture = try await fixture()
        let model = model(fixture)
        await model.load()

        await model.restore(try question(1, in: model))

        let versions = FakeItemHistory.Call.versions(ItemHistoryFixture.query)
        let restore = FakeItemHistory.Call.restore(
            ItemHistoryFixture.query, digest: "d1", currentDigest: ItemHistoryFixture.digest(of: now)
        )
        #expect(fixture.engine.versionBook.calls == [versions, versions, restore, versions])
        #expect(model.outcome == "The version is restored.")
        #expect(model.problem == nil)
        #expect(model.work == nil)
    }

    @Test("A restore that meets another change opens the choice between the two")
    func conflictGoesOn() async throws {
        let fixture = try await fixture()
        fixture.engine.versionBook.update { $0.restoreAnswer = TeamPublishInfo(edits: 1, conflicts: 1, unsent: 0, problem: nil) }
        let model = model(fixture)
        await model.load()

        await model.restore(try question(1, in: model))

        #expect(model.showsConflicts)
        #expect(model.problem?.step == .conflict)
        #expect(model.outcome == nil)
    }

    @Test("A copy that changes while the restore goes out is replaced by nothing, says so and shows once it is read again")
    func refusalStays() async throws {
        let fixture = try await fixture()
        let newer = ItemHistoryFixture.queryItem("select 3")
        fixture.engine.versionBook.update {
            $0.failures["restore"] = TeamConflictFixture.failure("sync.changed")
            $0.infoAfterRestore = ItemHistoryFixture.info(newer, versions: [ItemHistoryFixture.version(1, old)])
        }
        let model = model(fixture)
        await model.load()

        await model.restore(try question(1, in: model))

        #expect(model.problem?.text == ItemHistoryPresentation.changed.text)
        #expect(model.outcome == nil)
        #expect(fixture.engine.versionBook.calls.last == .versions(ItemHistoryFixture.query))
        #expect(model.history?.current == newer)
    }

    @Test("A deleted item comes back with no copy to replace")
    func restoresADeletedItem() async throws {
        let fixture = try await fixture()
        fixture.engine.versionBook.update { $0.info = ItemHistoryFixture.info(nil, versions: [ItemHistoryFixture.version(1, old)]) }
        let model = model(fixture)
        await model.load()

        await model.restore(try question(1, in: model))

        #expect(fixture.engine.versionBook.calls.contains(.restore(ItemHistoryFixture.query, digest: "d1", currentDigest: nil)))
        #expect(model.outcome == "The version is restored.")
    }

    @Test("The versions are read after a sync, so the vault's copy beside them is today's")
    func syncsFirst() async throws {
        let fixture = try await fixture()
        let passes = fixture.engine.passes
        let model = model(fixture)

        await model.load()

        #expect(fixture.engine.passes == passes + 1)
        #expect(model.read?.mayBeOld == false)
    }

    @Test("After a failed sync the versions show, none is called the current one, and Restore stays on")
    func failedSync() async throws {
        let fixture = try await fixture()
        fixture.engine.answerPasses(with: TeamConflictFixture.failure("sync.server"))
        let model = model(fixture)

        await model.load()

        #expect(model.read?.mayBeOld == true)
        #expect(model.problem == nil)
        #expect(!model.isCurrent(try version(2, in: model)))
        #expect(model.canRestore(try version(2, in: model)))

        await model.restore(try question(1, in: model))

        #expect(model.outcome == "The version is restored.")
    }

    @Test("The question about a connection this Mac has names the host a version leaves as it is")
    func questionNamesTheHost() async throws {
        let id = UUID().uuidString.lowercased()
        let item = TeamLibraryItemRef(kind: .connection, id: id)
        let held = TeamLibraryFixture.connection(id, name: "Prod")
        var old = held
        old.fieldsJson = TeamLibraryFixture.json((TeamLibraryFixture.object(held.fieldsJson) ?? [:]).merging(["port": 5_433]) { $1 })
        let fixture = try await TeamLibraryFixture(
            engine: FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [held])])
        )
        fixture.engine.versionBook.update {
            $0.info = ItemHistoryFixture.info(held, versions: [ItemHistoryFixture.version(1, old)])
        }
        fixture.library.start()
        try await waitUntil { !fixture.library.history.isEmpty && !fixture.library.content.connections.isEmpty }
        let model = ItemHistoryModel(
            target: fixture.library.historyTarget(item, in: TeamLibraryFixture.team, name: "Prod"),
            library: fixture.library,
            lookup: .none,
            readApprovals: { [] }
        )
        await model.load()

        let shown = try version(1, in: model)

        #expect(model.rows(of: shown).map(\.id) == ["/port"])
        #expect(try question(1, in: model).rows.contains { $0.id == "/host" && $0.to == .text("db.internal") })
    }

    @Test("Once the vault's copy is another than the one asked about, nothing is restored and the newest versions show")
    func movedWhileDeciding() async throws {
        let fixture = try await fixture()
        let model = model(fixture)
        await model.load()
        let question = try question(1, in: model)
        let newer = ItemHistoryFixture.queryItem("select 3")
        fixture.engine.versionBook.update {
            $0.info = ItemHistoryFixture.info(newer, versions: [ItemHistoryFixture.version(3, newer)] + $0.info.versions)
        }

        await model.restore(question)

        #expect(!restored(fixture))
        #expect(model.problem == ItemHistoryPresentation.changed)
        #expect(model.versions.count == 3)
        #expect(model.selection == 1)
        #expect(model.work == nil)
    }

    @Test("A plan that ended while the question was open restores nothing and says so")
    func endedPlan() async throws {
        let fixture = try await fixture()
        let model = model(fixture)
        await model.load()
        let question = try question(1, in: model)
        fixture.engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil
        )])

        await fixture.library.refresh()
        try await waitUntil { model.access?.canRestore == false }

        await model.restore(question)

        #expect(!restored(fixture))
        #expect(model.problem?.text == "The team's plan has ended, so nothing was restored.")
    }

    @Test("A restore that went through still says so when the versions can't be read again")
    func missedReload() async throws {
        let fixture = try await fixture()
        fixture.engine.versionBook.update { $0.versionsFailureAfterRestore = TeamConflictFixture.failure("sync.network") }
        let model = model(fixture)
        await model.load()

        await model.restore(try question(1, in: model))

        #expect(model.outcome == "The version is restored.")
        #expect(model.problem?.text.contains("needs a connection") == true)
        #expect(model.missedRead)
    }

    @Test("It closes once the vault is gone, and a failed read of the access doesn't close it")
    func lostVault() async throws {
        let fixture = try await fixture()
        let (model, deleted) = (model(fixture), DeletedVaultItemsModel(vaultID: TeamLibraryFixture.team, library: fixture.library))
        await model.load()
        fixture.engine.versionBook.update { $0.failures["access"] = TeamConflictFixture.failure("sync.server") }
        await fixture.library.refresh()
        #expect(model.access != nil)
        #expect(!model.isOver)

        fixture.engine.hold(teams: [])
        await fixture.library.refresh()

        try await waitUntil { model.isOver && deleted.isOver }
    }

    @Test("A server that no longer has the history takes its commands away")
    func accessReadAgain() async throws {
        let fixture = try await fixture()
        let model = model(fixture)
        fixture.engine.versionBook.update {
            $0.failures["versions"] = TeamConflictFixture.failure("sync.not_found")
            $0.access = .unavailable
        }

        await model.load()

        #expect(model.problem?.text == "The server has no version history for this.")
        #expect(fixture.library.historyVaultIDs.isEmpty)
        try await waitUntil { model.access == nil }
    }

    @Test("Clearing asks for the account once when the server wants it")
    func clearStepsUp() async throws {
        let fixture = try await fixture()
        fixture.engine.versionBook.update { $0.clearRefusals = [Self.stepUp] }
        let model = model(fixture)
        await model.load()

        await model.clear()

        #expect(fixture.stepUps.count == 1)
        #expect(fixture.engine.versionBook.calls.filter { $0 == .clear(ItemHistoryFixture.query) }.count == 2)
        #expect(model.outcome == "The history is cleared.")
    }

    @Test("A history opened in one sign-in asks nothing once it ended")
    func endedSignIn() async throws {
        let fixture = try await fixture()
        let model = model(fixture)
        try await fixture.refuseRefresh()
        try await waitUntil { fixture.library.history.isEmpty }

        await model.load()

        #expect(fixture.engine.versionBook.calls.isEmpty)
        #expect(model.problem != nil)
        try await waitUntil { model.isOver }
    }

    @Test("Clearing a whole vault is one call")
    func clearsVault() async throws {
        let fixture = try await fixture()
        let model = VaultHistoryModel(vaultID: TeamLibraryFixture.team, library: fixture.library)
        model.ask()

        await model.clear()

        #expect(fixture.engine.versionBook.calls == [.clearVault])
        #expect(model.outcome == "The history is cleared.")
    }

    @Test("An older server that clears no whole vault is not asked to")
    func olderServer() async throws {
        let fixture = try await fixture(access: .available(canRestore: true, canClear: true, canClearVault: false))
        let model = VaultHistoryModel(vaultID: TeamLibraryFixture.team, library: fixture.library)
        model.ask()

        await model.clear()

        #expect(fixture.engine.versionBook.calls.isEmpty)
    }
}
