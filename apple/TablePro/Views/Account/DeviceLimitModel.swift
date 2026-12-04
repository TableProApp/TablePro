import Combine
import Foundation

// The devices holding the license's 3 slots when the entitlement answered device_limit_reached (clients.md,
// Settings > Account). The app stays on the free tier until one is removed here or in the portal.
@MainActor
internal final class DeviceLimitModel: ObservableObject {
    struct Row: Equatable, Identifiable {
        let id: String
        let name: String
        let system: String
        let lastSeenAt: Date
        // Set while the device's offline file is valid: the server refuses to remove it until then.
        let offlineUntil: Date?
    }

    // Where Manage Devices goes: the account portal, or Settings > Account > Devices for an account with end-to-end
    // keys, whose devices the portal does not remove.
    enum DevicesPlace: Equatable {
        case accountDevices
        case portal(URL)
    }

    @Published private(set) var rows: [Row] = []
    @Published private(set) var removing: String?
    @Published private(set) var failure: String?
    @Published private(set) var isResolved = false
    @Published var pendingRemoval: Row?

    let services: AccountServices
    // The key flows a slot holder of an account with end-to-end keys is removed through.
    let keys: AccountKeysModel
    private let now: () -> Date
    private var stateObserver: AnyCancellable?
    private var keyObservers: Set<AnyCancellable> = []

    init(services: AccountServices, keys: AccountKeysModel, now: @escaping () -> Date = { Date() }) {
        self.services = services
        self.keys = keys
        self.now = now
        rows = Self.rows(state: services.access.state, now: now())
        isResolved = !Self.isDeviceLimit(services.access.state.refresh)
        // Once resolved the rows stay as they were, so the sheet does not empty out while it closes.
        stateObserver = services.access.$state
            .dropFirst()
            .sink { [weak self] state in
                guard let self else { return }
                isResolved = !Self.isDeviceLimit(state.refresh)
                if !isResolved {
                    rows = Self.rows(state: state, now: self.now())
                }
            }
        keys.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
            .store(in: &keyObservers)
        // The key flows removed the row without the account, so the slot it held is asked for here.
        keys.rowRemoved
            .sink { [weak self] _ in
                Task { await self?.refreshAfterKeyRemoval() }
            }
            .store(in: &keyObservers)
    }

    // Once a slot is free, unless a key change started here is still open: closing the sheet would end it.
    var closes: Bool {
        isResolved && keys.sheet == nil
    }

    var isBusy: Bool {
        removing != nil || keys.removingRow != nil || keys.sheet != nil
    }

    // Remove… on a row: the key flows take a slot holder of an account with end-to-end keys, else the account's own
    // removal asks to confirm.
    func requestRemoval(_ row: Row) async {
        failure = nil
        guard await !keys.offerRemoval(row: row.id, name: row.name) else { return }
        pendingRemoval = row
    }

    func devicesPlace() async -> DevicesPlace {
        await keys.accountHasKeys() ? .accountDevices : .portal(services.portal.portalDevices)
    }

    func remove(_ row: Row) async {
        pendingRemoval = nil
        failure = nil
        removing = row.id
        defer { removing = nil }
        do throws(AccountError) {
            try await services.removeDevice(row.id)
        } catch {
            failure = error.deviceRemovalDescription(signedInWith: services.access.state.signInMethod)
            return
        }
        if case .failed(let error) = services.access.state.refresh {
            failure = error.friendlyDescription
        }
    }

    private func refreshAfterKeyRemoval() async {
        if case .failed(let error) = await services.refreshEntitlement() {
            failure = error.friendlyDescription
        }
    }

    private static func isDeviceLimit(_ refresh: EntitlementRefreshState) -> Bool {
        if case .deviceLimitReached = refresh {
            return true
        }
        return false
    }

    private static func rows(state: AccountState, now: Date) -> [Row] {
        guard case .deviceLimitReached(let holders) = state.refresh else { return [] }
        return holders.map { device in
            Row(
                id: device.id,
                name: device.name,
                system: AccountCodes.systemName(platform: device.platform, osVersion: device.osVersion),
                lastSeenAt: device.lastSeenAt,
                offlineUntil: device.offlineFileValid(at: now) ? device.offlineUntil : nil
            )
        }
    }
}
