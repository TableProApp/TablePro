//
//  ItemHistoryModelTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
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
            $0.info = ItemHistoryInfo(
                current: now,
                unsentEdit: false,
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

        await model.restore(try version(1, in: model))

        #expect(fixture.engine.versionBook.calls == [
            .versions(ItemHistoryFixture.query), .restore(ItemHistoryFixture.query, digest: "d1"), .versions(ItemHistoryFixture.query),
        ])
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

        await model.restore(try version(1, in: model))

        #expect(model.showsConflicts)
        #expect(model.problem?.step == .conflict)
        #expect(model.outcome == nil)
    }

    @Test("What went wrong with a restore stays after the versions were read again")
    func refusalStays() async throws {
        let fixture = try await fixture()
        fixture.engine.versionBook.update { $0.failures["restore"] = FakeTeamConflictEngine.failure("sync.changed") }
        let model = model(fixture)
        await model.load()

        await model.restore(try version(1, in: model))

        #expect(model.problem?.step == .loadAgain)
        #expect(fixture.engine.versionBook.calls.last == .versions(ItemHistoryFixture.query))
    }

    @Test("A server that no longer has the history takes its commands away")
    func accessReadAgain() async throws {
        let fixture = try await fixture()
        let model = model(fixture)
        fixture.engine.versionBook.update {
            $0.failures["versions"] = FakeTeamConflictEngine.failure("sync.not_found")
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
    }

    @Test("Clearing a whole vault is one call")
    func clearsVault() async throws {
        let fixture = try await fixture()
        let model = VaultHistoryModel(vaultID: TeamLibraryFixture.team, library: fixture.library)

        await model.clear()

        #expect(fixture.engine.versionBook.calls == [.clearVault])
        #expect(model.outcome == "The history is cleared.")
    }

    @Test("An older server that clears no whole vault is not asked to")
    func olderServer() async throws {
        let fixture = try await fixture(access: .available(canRestore: true, canClear: true, canClearVault: false))
        let model = VaultHistoryModel(vaultID: TeamLibraryFixture.team, library: fixture.library)

        await model.clear()

        #expect(fixture.engine.versionBook.calls.isEmpty)
    }
}
