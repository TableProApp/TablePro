//
//  DeviceLimitModelTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct DeviceLimitModelTests {
    nonisolated private static let now = Date(timeIntervalSince1970: 1_793_000_000)
    nonisolated private static let offlineUntil = "2027-01-15T00:00:00Z"

    private static func fixtureAtTheLimit() async throws -> AccountFixture {
        let fixture = try AccountFixture(now: { Self.now })
        await fixture.server.set {
            $0.deviceLimitReached = true
            $0.limitHolders = [
                FakeAccountServer.device(
                    id: "dev_linux", name: "Workstation", machineID: String(repeating: "1", count: 64),
                    platform: "linux", osVersion: "Fedora 43"
                ),
                FakeAccountServer.device(
                    id: "dev_air", name: "Air-gapped Mac", machineID: String(repeating: "2", count: 64),
                    offlineUntil: Self.offlineUntil
                ),
                FakeAccountServer.device(id: "dev_mini", name: "Mac mini", machineID: String(repeating: "3", count: 64))
            ]
            $0.devices += $0.limitHolders
        }
        try await fixture.signIn()
        return fixture
    }

    @Test("The sheet lists the 3 devices holding the slots with the offline_until the 409 body gives, and lists no devices")
    func rowsCarryOfflineUntil() async throws {
        let fixture = try await Self.fixtureAtTheLimit()
        let model = DeviceLimitModel(services: fixture.services, keys: .idle(), now: { Self.now })

        let until = try Date(Self.offlineUntil, strategy: .iso8601)
        #expect(model.rows.map { $0.name } == ["Workstation", "Air-gapped Mac", "Mac mini"])
        #expect(model.rows.map { $0.offlineUntil } == [nil, until, nil])
        #expect(model.rows.first?.system == "Fedora 43")
        #expect(!model.isResolved)
        let listed = await fixture.server.requests.filter { $0.method == "GET" && $0.path.hasPrefix("/devices") }
        #expect(listed.isEmpty)
    }

    @Test("Removing a device frees the slot, and the refresh that follows unlocks the plan on this Mac")
    func removeResolves() async throws {
        let fixture = try await Self.fixtureAtTheLimit()
        let model = DeviceLimitModel(services: fixture.services, keys: .idle(), now: { Self.now })
        let row = try #require(model.rows.first { $0.id == "dev_mini" })

        await model.remove(row)

        #expect(model.isResolved)
        #expect(model.failure == nil)
        #expect(fixture.access.isAvailable(.iCloudSync))
        #expect(model.rows.count == 3, "The rows stay while the sheet closes")
    }

    @Test("A slot holder of an account with keys goes through the key removal, and the sheet stays until the key change ends")
    func keyedRemovalKeepsTheSheetForTheKeyChange() async throws {
        let fixture = try await Self.fixtureAtTheLimit()
        let keys = AccountKeysFixture()
        keys.flows.state = .approved(av: 3, keyDevice: "key-this")
        keys.flows.devices = [FakeAccountKeyFlows.device("key-mini", row: "dev_mini", name: "Mac mini")]
        let model = DeviceLimitModel(services: fixture.services, keys: keys.model(), now: { Self.now })
        let row = try #require(model.rows.first { $0.id == "dev_mini" })

        await model.requestRemoval(row)

        #expect(model.pendingRemoval == nil)
        let pending = try #require(model.keys.pendingRemoval)
        // The server frees the slot as the key flows remove the row.
        await fixture.server.set { $0.deviceLimitReached = false }
        await model.keys.remove(pending)

        try await waitUntil { model.isResolved }
        #expect(!model.closes, "The recovery key step is still open")
        #expect(await !fixture.server.requests.contains { $0.method == "DELETE" })
        model.keys.closeSheet()
        #expect(model.closes)
    }

    @Test("Without this Mac holding the keys of an account with them, the sheet removes nothing and says where to")
    func keyedRemovalWithoutTheKeysSaysWhere() async throws {
        let fixture = try await Self.fixtureAtTheLimit()
        let keys = AccountKeysFixture()
        keys.flows.state = .needsApproval(request: nil)
        let model = DeviceLimitModel(services: fixture.services, keys: keys.model(), now: { Self.now })
        let row = try #require(model.rows.first { $0.id == "dev_mini" })

        await model.requestRemoval(row)

        #expect(model.pendingRemoval == nil)
        #expect(model.keys.actionFailure?.message == AccountKeysText.removalNeedsKeys)
        #expect(await !fixture.server.requests.contains { $0.method == "DELETE" })
        #expect(!model.isResolved)
    }

    // The portal refuses to remove a device of an account with keys and says to do it in the app.
    @Test("Manage Devices goes to Settings > Account > Devices for an account with keys, and to the portal otherwise")
    func manageDevicesFollowsTheKeys() async throws {
        let fixture = try await Self.fixtureAtTheLimit()
        let keyed = AccountKeysFixture()
        keyed.flows.state = .needsApproval(request: nil)
        let keyedModel = DeviceLimitModel(services: fixture.services, keys: keyed.model(), now: { Self.now })
        let keyless = AccountKeysFixture()
        keyless.flows.state = .noKeys
        let keylessModel = DeviceLimitModel(services: fixture.services, keys: keyless.model(), now: { Self.now })

        #expect(await keyedModel.devicesPlace() == .accountDevices)
        #expect(await keylessModel.devicesPlace() == .portal(fixture.services.portal.portalDevices))
        #expect(await !fixture.server.requests.contains { $0.method == "DELETE" })
    }

    @Test("A device whose offline file is valid is refused with the reason, and the app stays on Free")
    func offlineDeviceIsRefused() async throws {
        let fixture = try await Self.fixtureAtTheLimit()
        let model = DeviceLimitModel(services: fixture.services, keys: .idle(), now: { Self.now })
        let row = try #require(model.rows.first { $0.id == "dev_air" })

        await model.remove(row)

        #expect(model.failure == AccountError.server(status: 409, code: "offline_file_active").deviceRemovalDescription(signedInWith: nil))
        #expect(!model.isResolved)
        #expect(fixture.access.check(.iCloudSync) == .notIncluded)
    }
}
