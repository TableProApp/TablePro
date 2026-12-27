//
//  TeamEncryptionSheetTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

// The owner's whole flow through the real sheet over a fake engine. The app has no launch with a signed-in fake, so
// this stands in for a UI test.
@MainActor
struct TeamEncryptionSheetTests {
    private typealias F = TeamEncryptionFixtures

    private static let teamWithoutKeys = TeamKeysFixtures.snapshot(version: nil)

    private func model(
        _ status: TeamEncryptionStatus = F.status(.off(requiredAfter: nil)),
        keys snapshot: TeamKeysSnapshot = TeamKeysFixtures.snapshot(),
        _ change: (inout FakeTeamEncryption.State) -> Void
    ) async throws -> (TeamEncryptionModel, TeamLibraryFixture) {
        let keys = FakeTeamKeysService()
        keys.update { $0.snapshot = snapshot }
        let engine = FakeTeamLibraryEngine()
        engine.encryption.update { state in
            state.statuses[TeamLibraryFixture.team] = status
            change(&state)
        }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let model = TeamEncryptionModel(
            team: TeamKeysTeam(id: TeamLibraryFixture.team, name: "Acme", role: .owner),
            library: fixture.library,
            keys: keys,
            stepUp: StepUpRetry { _ in }
        )
        return (model, fixture)
    }

    private func press(_ identifier: String, in window: NSWindow) async throws {
        try await waitUntil { HostedAccessibility.element(identifier, in: window) != nil }
        HostedAccessibility.press(try #require(HostedAccessibility.element(identifier, in: window)))
    }

    @Test("Turn On Anyway names who loses the library, then Keep settles the item in question and the sheet ends encrypted")
    func turnOnFlow() async throws {
        let ana = F.person(TeamKeysFixtures.ana, name: "Ana", reasons: [.oldApp], devices: [F.device("Ana's MacBook")])
        let item = F.item("q1")
        let (model, fixture) = try await model { state in
            state.check = F.check(people: [ana])
            state.progress = F.progress(.waitingForDecisions, undecided: [item])
            state.afterAnswer = F.progress(.done, done: 3)
        }
        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model),
            showing: "team-encryption-person-\(TeamKeysFixtures.ana)",
            size: NSSize(width: 560, height: 700)
        )
        defer { window.orderOut(nil) }

        let person = try #require(HostedAccessibility.element("team-encryption-person-\(TeamKeysFixtures.ana)", in: window))
        let spoken = [HostedAccessibility.label(of: person), HostedAccessibility.value(of: person)].compactMap { $0 }.joined()
        #expect(spoken.contains("Ana's MacBook"))

        try await press("team-encryption-confirm", in: window)
        try await press("team-encryption-keep-q1", in: window)
        try await waitUntil { HostedAccessibility.element("team-encryption-done", in: window) != nil }

        #expect(fixture.engine.encryption.calls == [
            .check,
            .turnOn(acknowledged: [TeamKeysFixtures.ana]),
            .answer([TeamItemAnswer(record: item.record, digest: item.digest, keeps: true)]),
        ])
    }

    @Test("A blocker keeps Turn On from doing anything until its fix ran")
    func blockedFlow() async throws {
        let (model, fixture) = try await model(keys: Self.teamWithoutKeys) { $0.check = F.check(blockers: [.notHolder]) }
        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model),
            showing: "team-encryption-create-keys",
            size: NSSize(width: 560, height: 700)
        )
        defer { window.orderOut(nil) }

        try await press("team-encryption-confirm", in: window)
        fixture.engine.encryption.update { $0.check = F.check() }
        try await press("team-encryption-create-keys", in: window)
        try await waitUntil { model.check?.blockers.isEmpty == true && model.work == nil }

        #expect(fixture.engine.encryption.calls == [.check, .check])
    }

    @Test("After a restore the sheet says why, before anything is turned on")
    func afterRestore() async throws {
        let (model, _) = try await model(F.status(.undone)) { $0.check = F.check(state: .undone) }

        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model), showing: "team-encryption-after-restore", size: NSSize(width: 560, height: 500)
        )
        window.orderOut(nil)
    }

    @Test("Only a conversion that runs on this Mac says it goes on after the sheet closes", arguments: [
        (TeamEncryptionProgress.Phase.converting, true), (.paused, false),
    ] as [(TeamEncryptionProgress.Phase, Bool)])
    func goesOn(phase: TeamEncryptionProgress.Phase, goesOn: Bool) async throws {
        let (model, _) = try await model(F.status(.sealing)) { $0.progress = F.progress(phase) }
        await model.refresh()

        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model),
            showing: goesOn ? "team-encryption-pause" : "team-encryption-resume",
            size: NSSize(width: 560, height: 500)
        )
        defer { window.orderOut(nil) }

        #expect((HostedAccessibility.element("team-encryption-goes-on", in: window) != nil) == goesOn)
    }

    @Test("Long names, every blocker and old computers draw in light and dark")
    func drawsLongContent() async throws {
        let long = "Quarterly revenue reconciliation across every regional warehouse"
        let ana = F.person("acct_ana", name: "Ana, \(long)", email: "ana@example.com", reasons: [.noKeys, .oldApp], devices: [
            F.device("Ana's MacBook, \(long)"),
        ])
        let checks = [
            ("blockers", F.check(blockers: [
                .rotationDue, .unsentEdits(4), .openConflicts(2), .stoppedDevice,
                .tooLarge([TeamEncryptionItem(kind: .query, id: "q1", name: long)]),
            ])),
            ("people", F.check(people: [ana], soleHolder: true)),
        ]
        for (part, check) in checks {
            let (model, _) = try await model { $0.check = check }
            await model.prepareSheet()
            try Self.record(AnyView(TeamEncryptionSheet(model: model)), part: part)
        }
        let (deciding, _) = try await model(F.status(.sealing)) {
            $0.progress = F.progress(.waitingForDecisions, undecided: Self.questions(long))
        }
        await deciding.refresh()
        try Self.record(AnyView(TeamEncryptionSheet(model: deciding)), part: "keep-or-remove")
        let wait = TeamLibraryWaitPresentation(TeamLibraryWait(teamID: "t1", teamName: long, role: .editor, reason: .undone))
        try Self.record(AnyView(TeamLibraryWaitNoticeRow(notice: wait).frame(width: 250)), part: "sidebar-notice")
    }

    private static func questions(_ long: String) -> [TeamItemToDecide] {
        [
            F.item("c1", kind: .connection, name: "Warehouse", connection: TeamItemToDecide.Connection(
                engine: "postgresql", host: "db.internal", port: "5432", database: "shop", username: "app", sshHost: "jump",
                tunnelCommand: "ssh -N -L 5432:db.internal:5432 jump, \(long)", startupCommands: "set role reporting"
            ), query: nil, others: [
                TeamItemToDecide.Member(path: "sshConfig.port", value: "22"),
                TeamItemToDecide.Member(path: "additionalFields.pgPassword", value: nil),
            ], reason: .notOnThisDevice),
            F.item("q1", name: long, reason: .refused(code: "too_large")),
            F.item("c2", kind: .connection, name: "Moved", connection: TeamItemToDecide.Connection(
                engine: "postgresql", host: "new.example.com", port: "6432"
            ), query: nil, others: [TeamItemToDecide.Member(path: "sshConfig.port", value: "2222")], reason: .waitingForApproval, destinationChanged: true),
            F.item("x1", kind: nil, name: nil, query: nil, others: [
                TeamItemToDecide.Member(path: "target", value: "example.com"),
            ], reason: .notOnThisDevice),
            F.item("Q1", name: "Duplicate", reason: .sameId),
            F.item("q2", reason: .refused(code: "quota_exceeded")),
        ]
    }

    @Test("Keep and Remove show with the whole connection, and a refused item offers Remove without Keep", arguments: 0..<6)
    func decisionRows(index: Int) async throws {
        let item = Self.questions("Report")[index]
        let (model, _) = try await model(F.status(.sealing)) {
            $0.progress = F.progress(.waitingForDecisions, undecided: [item])
        }
        await model.refresh()

        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model),
            showing: "team-encryption-remove-\(item.record.id)",
            size: NSSize(width: 560, height: 700)
        )
        defer { window.orderOut(nil) }

        #expect((HostedAccessibility.element("team-encryption-keep-\(item.record.id)", in: window) != nil) == item.canKeep)
        let tryAgain = HostedAccessibility.element("team-encryption-try-again-\(item.record.id)", in: window)
        #expect((tryAgain != nil) == item.canTryAgain)
        let connection = HostedAccessibility.element("team-encryption-connection-\(item.record.id)", in: window)
        #expect((connection != nil) == (item.connection != nil))
        let destination = HostedAccessibility.element("team-encryption-destination-\(item.record.id)", in: window)
        #expect((destination != nil) == item.signsInElsewhere)
        #expect(HostedAccessibility.element("team-encryption-reason-\(item.record.id)", in: window) != nil)
    }

    @Test("An item that changed while the list was open still says why it is there")
    func changedItemKeepsItsReason() async throws {
        let shown = F.item("q1", digest: "d1", reason: .notOnThisDevice)
        let (model, _) = try await model(F.status(.sealing)) {
            $0.progress = F.progress(.waitingForDecisions, undecided: [shown])
            $0.afterAnswer = F.progress(.waitingForDecisions, undecided: [F.item("q1", digest: "d2", reason: .waitingForApproval)])
        }
        await model.refresh()
        await model.decide(shown, keeps: true)
        #expect(model.changedItems == [shown.record])

        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model),
            showing: "team-encryption-reason-q1",
            size: NSSize(width: 560, height: 700)
        )
        defer { window.orderOut(nil) }

        let reason = try #require(HostedAccessibility.element("team-encryption-reason-q1", in: window))
        #expect(HostedAccessibility.value(of: reason) == TeamEncryptionText.reason(.waitingForApproval))
        #expect(HostedAccessibility.element("team-encryption-changed-q1", in: window) != nil)
    }

    @Test("An owner without a seat is offered the web page that gives one")
    func seatlessSheet() async throws {
        let (model, _) = try await model { $0.failures["check"] = TeamConflictFixture.failure("sync.seat_required") }
        var opened = 0
        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model, openSeats: { opened += 1 }),
            showing: "team-encryption-seats",
            size: NSSize(width: 560, height: 500)
        )
        defer { window.orderOut(nil) }

        try await press("team-encryption-seats", in: window)

        #expect(opened == 1)
    }

    @Test("Every state of the section and the sheet draws in light and dark", arguments: [
        F.status(.unavailable), F.status(.off(requiredAfter: nil)), F.status(.sealing), F.status(.sealed, unreadable: 2), F.status(.sealed, waiting: 2),
        F.status(.undone), F.status(.serverTooOld),
    ])
    func draws(status: TeamEncryptionStatus) async throws {
        let (model, _) = try await model(status) { state in
            state.progress = F.progress(.waitingForDecisions, undecided: [F.item("q1")])
            state.itemsToSendAgain = [TeamEncryptionItem(kind: .query, id: "q1", name: "Orders")]
        }
        await model.refresh()
        await model.prepareSheet()
        try Self.record(AnyView(Form { TeamEncryptionSection(model: model) }.formStyle(.grouped)), part: "section")
        if model.canTurnOn || status.state == .sealing {
            try Self.record(AnyView(TeamEncryptionSheet(model: model)), part: "sheet")
        }
    }

    private static func record(_ view: AnyView, part: String) throws {
        for (name, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            let png = try render(view, appearance: appearance)
            #expect(png.count > 1_000, "\(part) drew nothing in \(name)")
            Attachment.record(png, named: "team-encryption-\(part)-\(name).png")
        }
    }

    private static func render(_ view: AnyView, appearance: NSAppearance.Name) throws -> Data {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 560), styleMask: [.titled], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: appearance)
        window.contentView = host
        defer { window.contentView = nil }
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        return try #require(bitmap.representation(using: .png, properties: [:]))
    }
}
