//
//  ConnectionEditorQuitTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct ConnectionEditorQuitTests {
    private func postgres(name: String) -> DatabaseConnection {
        DatabaseConnection(name: name, host: "db.example.com", port: 5_432, database: "orders", username: "app", type: .postgresql)
    }

    private func editor(
        _ fixture: ConnectionEditorStoreFixture,
        _ connection: DatabaseConnection,
        host: String? = nil
    ) -> ConnectionEditorSheetController {
        let controller = ConnectionEditorSheetController(store: fixture.makeStore(.edit(connectionId: connection.id)))
        if let host {
            controller.formStore.update { $0.host = host }
        }
        return controller
    }

    // The library fixture and the store's folder live as long as the editor using them.
    private struct TeamEditor {
        let team: TeamLibraryFixture
        let storage: ConnectionEditorStoreFixture
        let editor: ConnectionEditorSheetController
    }

    // A recorder a quit running in its own task can write to.
    @MainActor
    private final class Answers {
        var choices: [ConnectionEditorCloseGuard.Choice]
        var asked = 0
        var rounds = 0

        init(_ choices: [ConnectionEditorCloseGuard.Choice]) {
            self.choices = choices
        }

        func next() -> ConnectionEditorCloseGuard.Choice {
            asked += 1
            return choices.isEmpty ? .cancel : choices.removeFirst()
        }
    }

    private func teamEditor(
        answering answer: Result<TeamPublishInfo, CoreError>? = nil
    ) async throws -> TeamEditor {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .editor, items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])
        if let answer {
            engine.answerPublishes(with: answer)
        }
        let team = try await TeamLibraryFixture(engine: engine)
        team.library.start()
        try await waitUntil { !team.library.content.connections.isEmpty }
        let original = try #require(team.library.content.connections.first)
        let target = TeamCopyTarget(original: original, secrets: nil, destination: team.library.destination(original.teamID))
        let storage = try ConnectionEditorStoreFixture()
        let controller = ConnectionEditorSheetController(
            store: storage.makeStore(.editTeamCopy(target), teamLibrary: team.library)
        )
        controller.formStore.update { $0.portText = "5433" }
        return TeamEditor(team: team, storage: storage, editor: controller)
    }

    private func neverReviewed(_ count: Int, _ front: ConnectionEditorSheetController) -> WindowCloseReview.Answer {
        Issue.record("Review Changes asked about \(count) editors")
        return .cancel
    }

    @Test("An editor still at its engine step has nothing to save and is not asked")
    func engineStepIsNotAsked() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let choosing = ConnectionEditorSheetController(newConnectionMaking: { fixture.makeStore($0) })
        defer { choosing.close() }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [choosing] }, review: neverReviewed) { _, _ in
            Issue.record("An editor with no form was asked")
            return .cancel
        }

        #expect(approved)
    }

    @Test("An editor with nothing to save is not asked, and the quit goes on")
    func cleanEditorIsNotAsked() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        fixture.seed([connection])
        let clean = editor(fixture, connection)
        defer { clean.close() }
        var asked: [String] = []

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [clean] }, review: neverReviewed) { _, prompt in
            asked.append(prompt.connectionName)
            return .cancel
        }

        #expect(approved)
        #expect(asked.isEmpty)
    }

    @Test("A changed profile page stops the quit, since the editor's question doesn't cover it")
    func changedProfileStopsTheQuit() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        fixture.seed([connection])
        let controller = editor(fixture, connection)
        defer { controller.close() }
        controller.formStore.presentSSHProfileCreation()
        try await waitUntil { controller.step == .profile }
        controller.updateProfileChanges(true)

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [controller] }, review: neverReviewed) { _, _ in
            Issue.record("The quit asked over the profile page")
            return .dontSave
        }

        #expect(!approved)
        #expect(controller.step == .profile)
    }

    @Test("Cancel stops the quit and writes nothing")
    func cancelStopsTheQuit() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        fixture.seed([connection])
        let edited = editor(fixture, connection, host: "replica.example.com")
        defer { edited.close() }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .cancel
        }

        #expect(!approved)
        #expect(!edited.formStore.isClosing)
        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "db.example.com")
    }

    @Test("Don't Save lets the quit go on and writes nothing")
    func dontSaveQuits() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        fixture.seed([connection])
        let edited = editor(fixture, connection, host: "replica.example.com")
        defer { edited.close() }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .dontSave
        }

        #expect(approved)
        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "db.example.com")
    }

    @Test("Save writes the edits without connecting, closes the editor and lets the quit go on")
    func saveQuits() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        let other = postgres(name: "Billing")
        fixture.seed([connection, other])
        let edited = editor(fixture, connection, host: "replica.example.com")
        let clean = editor(fixture, other)
        defer { clean.close() }
        var prompts: [ConnectionEditorSavePrompt] = []

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [clean, edited] }, review: neverReviewed) { _, prompt in
            prompts.append(prompt)
            return .save
        }

        #expect(approved)
        #expect(prompts == [ConnectionEditorSavePrompt(connectionName: "Orders")])
        #expect(edited.formStore.isClosing)
        #expect(fixture.storage.loadConnection(id: connection.id)?.host == "replica.example.com")
    }

    @Test("A Save that fails stops the quit and leaves the editor on the issue")
    func failedSaveStopsTheQuit() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let connection = postgres(name: "Orders")
        fixture.seed([connection])
        let edited = editor(fixture, connection, host: "replica.example.com")
        defer { edited.close() }
        edited.formStore.setPort("99999")
        edited.formStore.selectedFacet = .appearance

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .save
        }

        #expect(!approved)
        #expect(!edited.formStore.isClosing)
        #expect(edited.formStore.selectedFacet == .general)
        #expect(edited.formStore.revealedIssue(for: .builtIn(.port)) != nil)
        #expect(fixture.storage.loadConnection(id: connection.id)?.port == 5_432)
    }

    @Test("Two or more editors with changes ask Review Changes once, then each in turn, and a Cancel stops before the next")
    func reviewAsksEachEditorInTurn() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        let billing = postgres(name: "Billing")
        let reports = postgres(name: "Reports")
        fixture.seed([orders, billing, reports])
        let first = editor(fixture, orders, host: "one.example.com")
        let second = editor(fixture, billing, host: "two.example.com")
        let third = editor(fixture, reports, host: "three.example.com")
        defer {
            first.close()
            second.close()
            third.close()
        }
        var reviewed: [Int] = []
        var asked: [String] = []

        let approved = await ConnectionEditorSheetController.prepareToTerminate(
            { [first, second, third] },
            review: { count, front in
                reviewed.append(count)
                #expect(front === first)
                return .review
            },
            ask: { _, prompt in
                asked.append(prompt.connectionName)
                return prompt.connectionName == "Orders" ? .dontSave : .cancel
            }
        )

        #expect(!approved)
        #expect(reviewed == [3])
        #expect(asked == ["Orders", "Billing"])
        #expect(fixture.storage.loadConnection(id: reports.id)?.host == "db.example.com")
    }

    @Test("Discard Changes lets the quit go on without asking any editor or writing anything")
    func discardChangesQuits() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        let billing = postgres(name: "Billing")
        fixture.seed([orders, billing])
        let first = editor(fixture, orders, host: "one.example.com")
        let second = editor(fixture, billing, host: "two.example.com")
        defer {
            first.close()
            second.close()
        }
        var asked = 0

        let approved = await ConnectionEditorSheetController.prepareToTerminate(
            { [first, second] },
            review: { _, _ in .discard },
            ask: { _, _ in
                asked += 1
                return .cancel
            }
        )

        #expect(approved)
        #expect(asked == 0)
        #expect(fixture.storage.loadConnection(id: orders.id)?.host == "db.example.com")
        #expect(fixture.storage.loadConnection(id: billing.id)?.host == "db.example.com")
    }

    @Test("Cancel in Review Changes stops the quit without asking any editor")
    func cancelledReviewStopsTheQuit() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        let billing = postgres(name: "Billing")
        fixture.seed([orders, billing])
        let first = editor(fixture, orders, host: "one.example.com")
        let second = editor(fixture, billing, host: "two.example.com")
        defer {
            first.close()
            second.close()
        }
        var asked = 0

        let approved = await ConnectionEditorSheetController.prepareToTerminate(
            { [first, second] },
            review: { _, _ in .cancel },
            ask: { _, _ in
                asked += 1
                return .dontSave
            }
        )

        #expect(!approved)
        #expect(asked == 0)
    }

    @Test("An editor that gets changes while another editor's question is up is asked too")
    func editorChangedMeanwhileIsAsked() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        let billing = postgres(name: "Billing")
        fixture.seed([orders, billing])
        let first = editor(fixture, orders, host: "one.example.com")
        let second = editor(fixture, billing)
        defer {
            first.close()
            second.close()
        }
        var asked: [String] = []

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [first, second] }, review: neverReviewed) { _, prompt in
            asked.append(prompt.connectionName)
            if prompt.connectionName == "Orders" {
                second.formStore.update { $0.host = "two.example.com" }
            }
            return .dontSave
        }

        #expect(approved)
        #expect(asked == ["Orders", "Billing"])
    }

    @Test("An editor closed while another editor's question is up is never asked")
    func editorClosedMeanwhileIsSkipped() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        let billing = postgres(name: "Billing")
        fixture.seed([orders, billing])
        let first = editor(fixture, orders, host: "one.example.com")
        let second = editor(fixture, billing, host: "two.example.com")
        defer { first.close() }
        var asked: [String] = []

        let approved = await ConnectionEditorSheetController.prepareToTerminate(
            { [first, second] },
            review: { _, _ in .review },
            ask: { _, prompt in
                asked.append(prompt.connectionName)
                second.close()
                return .dontSave
            }
        )

        #expect(approved)
        #expect(asked == ["Orders"])
        #expect(second.formStore.isClosing)
    }

    @Test("Save on a team's copy waits until the team takes the edit, then lets the quit go on")
    func teamCopySaveQuits() async throws {
        let fixture = try await teamEditor()
        let (team, edited) = (fixture.team, fixture.editor)
        defer { edited.close() }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .save
        }

        #expect(approved)
        #expect(team.engine.connectionEdits.first?.connection.connection.port == 5_433)
        #expect(edited.formStore.isClosing)
        #expect(!edited.formStore.isPublishingTeamCopy)
    }

    @Test("A team edit kept on this Mac to go later lets the quit go on once its message is read")
    func queuedTeamEditQuitsAfterItsMessage() async throws {
        let fixture = try await teamEditor(
            answering: .success(TeamPublishInfo(edits: 0, conflicts: 0, unsent: 1, problem: "sync.network"))
        )
        let (team, edited) = (fixture.team, fixture.editor)
        defer { edited.close() }
        var shown: [TeamLibraryPublishOutcome] = []
        edited.formStore.presentTeamPublishOutcome = { shown.append($0) }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .save
        }

        #expect(approved)
        #expect(shown == [.finished(.queued(.offline))])
        #expect(team.engine.connectionEdits.count == 1)
    }

    @Test("A team edit the team refuses stops the quit, and the editor says why")
    func refusedTeamEditStopsTheQuit() async throws {
        let fixture = try await teamEditor(
            answering: .failure(TeamConflictFixture.failure("sync.team_library.not_writable"))
        )
        let edited = fixture.editor
        defer { edited.close() }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .save
        }

        #expect(!approved)
        #expect(!edited.formStore.isClosing)
        #expect(ConnectionEditorPresentations.alertsSaveError(edited.formStore.saveError))
    }

    @Test("A team edit that meets a teammate's stops the quit and shows the conflicts")
    func conflictingTeamEditStopsTheQuit() async throws {
        let fixture = try await teamEditor(
            answering: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil))
        )
        let edited = fixture.editor
        defer { edited.close() }
        var shown: [TeamLibraryPublishOutcome] = []
        edited.formStore.presentTeamPublishOutcome = { shown.append($0) }

        let approved = await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
            .save
        }

        #expect(!approved)
        #expect(shown == [.finished(.conflicts(1))])
    }

    @Test("A team Save already on its way when Quit is chosen is waited for, and nothing is asked")
    func teamSaveInFlightIsWaitedFor() async throws {
        let fixture = try await teamEditor()
        let (team, edited) = (fixture.team, fixture.editor)
        defer { edited.close() }
        let gate = AsyncGate()
        team.engine.holdNextConnectionEdit(at: gate)
        _ = edited.formStore.save()
        let answers = Answers([.cancel])

        let quit = Task {
            await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
                answers.next()
            }
        }
        await gate.arrived(1)
        #expect(edited.formStore.isPublishingTeamCopy)
        await gate.open()

        #expect(await quit.value)
        #expect(answers.asked == 0)
        #expect(team.engine.connectionEdits.count == 1)
    }

    @Test("Every team Save on its way is read, also one that meets a teammate's change while another is waited for")
    func everyPublishInFlightIsRead() async throws {
        let held = try await teamEditor()
        let conflicting = try await teamEditor(
            answering: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil))
        )
        defer {
            held.editor.close()
            conflicting.editor.close()
        }
        conflicting.editor.formStore.presentTeamPublishOutcome = { _ in }
        let heldGate = AsyncGate()
        let conflictingGate = AsyncGate()
        held.team.engine.holdNextConnectionEdit(at: heldGate)
        conflicting.team.engine.holdNextConnectionEdit(at: conflictingGate)
        _ = held.editor.formStore.save()
        _ = conflicting.editor.formStore.save()

        let answers = Answers([])

        let quit = Task {
            await ConnectionEditorSheetController.prepareToTerminate(
                {
                    answers.rounds += 1
                    return [held.editor, conflicting.editor]
                },
                review: neverReviewed
            ) { _, _ in .dontSave }
        }
        await heldGate.arrived(1)
        await conflictingGate.arrived(1)
        try await waitUntil { answers.rounds > 0 }
        await conflictingGate.open()
        try await waitUntil { !conflicting.editor.formStore.isPublishingTeamCopy }
        await heldGate.open()

        #expect(await quit.value == false)
    }

    @Test("A team edit saved in another editor while the quit asks, and met by a teammate's change, stops the quit")
    func teamEditSavedMeanwhileStopsTheQuit() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        fixture.seed([orders])
        let local = editor(fixture, orders, host: "one.example.com")
        let team = try await teamEditor(
            answering: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil))
        )
        defer {
            local.close()
            team.editor.close()
        }
        team.editor.formStore.presentTeamPublishOutcome = { _ in }
        var asked: [String] = []

        let approved = await ConnectionEditorSheetController.prepareToTerminate(
            { [local, team.editor] },
            review: { _, _ in .review },
            ask: { editor, prompt in
                asked.append(prompt.connectionName)
                if editor === local {
                    _ = team.editor.formStore.save()
                    _ = await team.editor.formStore.teamPublish?.value
                }
                return .dontSave
            }
        )

        #expect(!approved)
        #expect(asked == ["Orders"])
        #expect(team.editor.formStore.isClosing)
    }

    @Test("Discard Changes still waits for a team edit saved while it was asked, and stops when it meets a teammate's change")
    func discardWaitsForTeamEditSavedMeanwhile() async throws {
        let fixture = try ConnectionEditorStoreFixture()
        let orders = postgres(name: "Orders")
        fixture.seed([orders])
        let local = editor(fixture, orders, host: "one.example.com")
        let team = try await teamEditor(
            answering: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil))
        )
        defer {
            local.close()
            team.editor.close()
        }
        team.editor.formStore.presentTeamPublishOutcome = { _ in }
        var asked = 0

        let approved = await ConnectionEditorSheetController.prepareToTerminate(
            { [local, team.editor] },
            review: { _, _ in
                _ = team.editor.formStore.save()
                return .discard
            },
            ask: { _, _ in
                asked += 1
                return .cancel
            }
        )

        #expect(!approved)
        #expect(asked == 0)
        #expect(fixture.storage.loadConnection(id: orders.id)?.host == "db.example.com")
    }

    @Test("An edit typed while the team's Save was on its way is asked about again")
    func editTypedDuringTheTeamSaveIsAskedAgain() async throws {
        let fixture = try await teamEditor()
        let (team, edited) = (fixture.team, fixture.editor)
        defer { edited.close() }
        let gate = AsyncGate()
        team.engine.holdNextConnectionEdit(at: gate)
        let answers = Answers([.save, .dontSave])

        let quit = Task {
            await ConnectionEditorSheetController.prepareToTerminate({ [edited] }, review: neverReviewed) { _, _ in
                answers.next()
            }
        }
        await gate.arrived(1)
        edited.formStore.update { $0.name = "Production" }
        await gate.open()

        #expect(await quit.value)
        #expect(answers.asked == 2)
        #expect(team.engine.connectionEdits.first?.connection.connection.name == "Prod")
    }
}
