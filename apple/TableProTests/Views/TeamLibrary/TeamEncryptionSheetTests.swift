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

    private func model(
        _ status: TeamEncryptionStatus = F.status(.off(requiredAfter: nil)),
        _ change: (inout FakeTeamEncryption.State) -> Void
    ) async throws -> (TeamEncryptionModel, TeamLibraryFixture) {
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
            keys: FakeTeamKeysService(),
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
        let ana = F.person(TeamKeysFixtures.ana, name: "Ana", reasons: [.oldApp], devices: [
            TeamEncryptionCheck.Device(name: "Ana's MacBook", platform: "macos", appVersion: "0.88.0", lastSeen: nil),
        ])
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
        let (model, fixture) = try await model { $0.check = F.check(blockers: [.rotationDue]) }
        let window = try await HostedAccessibility.host(
            TeamEncryptionSheet(model: model),
            showing: "team-encryption-rotate-key",
            size: NSSize(width: 560, height: 700)
        )
        defer { window.orderOut(nil) }

        try await press("team-encryption-confirm", in: window)
        fixture.engine.encryption.update { $0.check = F.check() }
        try await press("team-encryption-rotate-key", in: window)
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

    @Test("Every state of the section and the sheet draws in light and dark", arguments: [
        F.status(.unavailable), F.status(.off(requiredAfter: nil)), F.status(.sealing), F.status(.sealed, unreadable: 2),
        F.status(.undone), F.status(.serverTooOld),
    ])
    func draws(status: TeamEncryptionStatus) async throws {
        let (model, _) = try await model(status) { state in
            state.progress = F.progress(.waitingForDecisions, undecided: [F.item("q1")])
            state.itemsToSendAgain = [TeamEncryptionItem(kind: .query, id: "q1", name: "Orders")]
        }
        await model.refresh()
        await model.prepareSheet()
        for (name, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            let section = Form { TeamEncryptionSection(model: model) }.formStyle(.grouped)
            let views: [(String, AnyView)] = [("section", AnyView(section)), ("sheet", AnyView(TeamEncryptionSheet(model: model)))]
            for (part, view) in views {
                let png = try Self.render(view, appearance: appearance)
                #expect(png.count > 1_000, "\(part) drew nothing in \(name)")
                Attachment.record(png, named: "team-encryption-\(part)-\(name).png")
            }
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
