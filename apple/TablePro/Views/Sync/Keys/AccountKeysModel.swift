import Combine
import Foundation
import os
import TableProFFI
import TableProLogRedaction

// Settings > Account > End-to-End Encryption: this Mac's key state, the devices holding the account's keys, the
// requests waiting for approval, and the sheets of each flow (core ADR 0056, Approving a device and Account flows).
@MainActor
internal final class AccountKeysModel: ObservableObject {
    enum Sheet: Identifiable {
        case recoveryKey(AccountRecoveryKeyFlow)
        case approval(AccountApprovalFlow)
        case removal(AccountRemovalFlow)
        case recover(AccountRecoverFlow)

        var id: UUID {
            switch self {
            case .recoveryKey(let flow): flow.id
            case .approval(let flow): flow.id
            case .removal(let flow): flow.id
            case .recover(let flow): flow.id
            }
        }
    }

    // A removal waiting for the person to confirm it.
    enum PendingRemoval: Equatable {
        // A device holding the account's keys: its row behind a step-up, then the recovery key and the key change.
        case keyDevice(AccountDeviceInfo)
        // A row holding none of them, as a device never approved: the step-up and the row, with nothing to change.
        case row(id: String, name: String)

        var name: String {
            switch self {
            case .keyDevice(let device): AccountKeysText.deviceName(device.name)
            case .row(_, let name): name
            }
        }
    }

    // The page's own pass, which an `unknown` key state waits for. It always ends, so the page never waits on it for
    // good.
    enum KeysPass: Equatable {
        case notRun
        case running
        case failed(String)
        case done
    }

    // How often an approved Mac reads the requests waiting for it while the page is on screen.
    static let requestsInterval: Duration = .seconds(5)

    private static let logger = Logger(subsystem: "com.TablePro", category: "AccountKeys")

    @Published private(set) var state = AccountRemote<KeyStateInfo>()
    @Published private(set) var devices = AccountRemote<[AccountDeviceInfo]>()
    @Published private(set) var requests: [ApprovalRequestInfo] = []
    @Published private(set) var keysPass = KeysPass.notRun
    @Published private(set) var checkedJustNow = false
    @Published private(set) var notices: [AccountKeyNotice] = []
    // The notice being dismissed.
    @Published private(set) var dismissing: String?
    // The key device whose row is being removed.
    @Published private(set) var removing: String?
    // The device row a removal is choosing its way for or removing, for the pages that list rows.
    @Published private(set) var removingRow: String?
    @Published var sheet: Sheet?
    @Published var pendingRemoval: PendingRemoval?
    @Published var actionFailure: AccountActionFailure?
    // The request a notice's Approve… named, whose approval opens once a read lists it.
    private(set) var pendingReview: String?
    // Each device row this model removed, once the server took it.
    let rowRemoved = PassthroughSubject<String, Never>()
    // The removal whose confirmation timed out, which the failure's Try Again starts again.
    private var removalToRetry: PendingRemoval?

    let environment: AccountKeysEnvironment
    // The reset rows, over the same service and step-up, kept with the page so a return to it shows what it read.
    private(set) lazy var resets = ResetKeysModel(environment: environment)
    private var changes: Set<AnyCancellable> = []
    private var reloading: Task<Void, Never>?
    private var reloadsAgain = false
    // Bumped when the account signs in or out, so a read still out for the old one lands nowhere, and the page runs
    // its pass again for the new one.
    @Published private(set) var generation = 0

    init(environment: AccountKeysEnvironment) {
        self.environment = environment
        environment.keyChanges
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in
                guard let self else { return }
                Task { await self.reload() }
            }
            .store(in: &changes)
        environment.accountChanges
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in
                Task { @MainActor [weak self] in
                    self?.forgetAccount()
                    await self?.reload()
                }
            }
            .store(in: &changes)
    }

    var isApproved: Bool {
        if case .approved? = state.value { return true }
        return false
    }

    // Devices first by this Mac, then by when each joined, oldest first.
    var sortedDevices: [AccountDeviceInfo] {
        (devices.value ?? []).sorted { lhs, rhs in
            if lhs.thisDevice != rhs.thisDevice { return lhs.thisDevice }
            return (lhs.addedAtUs ?? .max) < (rhs.addedAtUs ?? .max)
        }
    }

    // One read at a time; a change that lands during one reads again once it ends. A failed read keeps what was shown.
    // The task clears itself with no suspension after its last check, so a request in between is never lost.
    func reload() async {
        reloadsAgain = true
        if let reloading {
            await reloading.value
            return
        }
        let task = Task { [weak self] in
            guard let self else { return }
            while reloadsAgain {
                reloadsAgain = false
                await read()
            }
            reloading = nil
        }
        reloading = task
        await task.value
    }

    // As the page opens, and its Try Again: what this Mac holds, then once a pass has run, what other devices changed
    // since (E2E F21). A pass that fails, as offline, keeps the first read. One at a time.
    func refresh() async {
        guard keysPass != .running else { return }
        keysPass = .running
        let started = generation
        await reload()
        do {
            try await environment.flows().syncKeysNow()
        } catch {
            Self.logger.notice(
                "The pass for the keys page did not run: \(LogRedaction.publicDescription(of: error), privacy: .public)"
            )
            if started == generation {
                keysPass = .failed(AccountKeysText.message(for: error))
            }
            return
        }
        await reload()
        if started == generation {
            keysPass = .done
        }
    }

    func checkAgain() async {
        checkedJustNow = false
        await refresh()
        checkedJustNow = keysPass == .done && state.value == .locked(cause: .updateNeeded)
    }

    func forgetCheck() {
        checkedJustNow = false
    }

    // While the page is on screen. Cancelled with the page's task.
    func watchRequests() async {
        while !Task.isCancelled {
            do {
                try await environment.clock.sleep(for: Self.requestsInterval)
            } catch {
                return
            }
            guard isApproved, sheet == nil else { continue }
            await readRequests()
        }
    }

    // MARK: - Flows

    func setUpRecoveryKey() {
        sheet = .recoveryKey(AccountRecoveryKeyFlow(purpose: .setUp, flows: environment.flows))
    }

    func replaceRecoveryKey() {
        sheet = .recoveryKey(AccountRecoveryKeyFlow(purpose: .replace, flows: environment.flows))
    }

    // A new request, or the one this Mac already has open.
    func askForApproval() {
        var open: String?
        if case .needsApproval(let request)? = state.value {
            open = request
        }
        sheet = .approval(newDeviceFlow(request: open))
    }

    func approve(_ request: ApprovalRequestInfo) {
        sheet = .approval(AccountApprovalFlow(role: .approver(request), flows: environment.flows, clock: environment.clock))
    }

    // From a notice. A request that ended meanwhile opens nothing, and the page lists what is still open. One asked
    // for while another sheet is up waits for it to close, since closing it reads again.
    func review(request: String) {
        pendingReview = request
        Task { await reload() }
    }

    private func openPendingReview() {
        guard let pending = pendingReview, sheet == nil else { return }
        pendingReview = nil
        guard let request = requests.first(where: { $0.request == pending }) else { return }
        approve(request)
    }

    func useRecoveryKey() {
        sheet = .recover(AccountRecoverFlow(flows: environment.flows))
    }

    // Remove… on a row in Account > Devices or the device limit sheet. A row of an account with keys goes only from a
    // device that holds them, behind a step-up (core ADR 0051, Removals), so it is removed here as on this page. False
    // leaves the row to the account's own removal: no keys on the account, or a Mac that can't tell, where a server
    // refusal then says why.
    func offerRemoval(row: String, name: String) async -> Bool {
        guard removingRow == nil, sheet == nil else { return true }
        let started = generation
        removingRow = row
        defer { removingRow = nil }
        guard let flows = await removalFlows() else { return false }
        guard started == generation else { return true }
        switch flows.state {
        // A license key's sign-in can't tell whether the account has keys; the server's refusal says what to do.
        case .noKeys, .noDeviceStore, .unknown, .notIncluded, .interactiveSignInRequired:
            return false
        case .needsApproval, .locked:
            actionFailure = AccountActionFailure(
                title: String(format: String(localized: "This Mac Can't Remove “%@”"), name),
                message: AccountKeysText.removalNeedsKeys
            )
        case .approved:
            do {
                var held = try await flows.service.rowKeyDevice(device: row)
                guard started == generation else { return true }
                // The row's name from the list the person picked it in, when the core's read named nothing.
                if held?.name == nil {
                    held?.name = name
                }
                pendingRemoval = held.map(PendingRemoval.keyDevice) ?? .row(id: row, name: name)
            } catch {
                guard started == generation else { return true }
                Self.logger.error("A row's key device did not load: \(LogRedaction.publicDescription(of: error), privacy: .public)")
                report(name, AccountKeysText.message(for: error))
            }
        }
        return true
    }

    func remove(_ removal: PendingRemoval) async {
        switch removal {
        case .keyDevice(let device):
            await remove(device)
        case .row(let row, let name):
            pendingRemoval = nil
            let started = generation
            // A row approved while the person confirmed held keys after all, so they change as for any other.
            guard case .removed(var held?) = await removeRow(row, name: name, for: removal, started: started) else { return }
            if held.name == nil {
                held.name = name
            }
            await askForKeyChange(lost: held, started: started)
        }
    }

    // The row goes first; then the recovery key and the review. A device whose row is already gone goes straight to the
    // recovery key.
    func remove(_ device: AccountDeviceInfo) async {
        pendingRemoval = nil
        let started = generation
        if let row = device.device {
            removing = device.keyDevice
            defer { removing = nil }
            let removed = await removeRow(
                row,
                name: AccountKeysText.deviceName(device.name),
                for: .keyDevice(device),
                started: started
            )
            guard case .removed = removed else { return }
        }
        await askForKeyChange(lost: device, started: started)
    }

    // Try Again on a removal whose confirmation in the browser timed out: the same removal, with a new confirmation.
    func retryRemoval() async {
        guard let removal = removalToRetry else { return }
        removalToRetry = nil
        actionFailure = nil
        await remove(removal)
    }

    private func askForKeyChange(lost: AccountDeviceInfo, started: Int) async {
        guard started == generation else { return }
        sheet = .removal(AccountRemovalFlow(
            lost: lost,
            flows: environment.flows,
            portal: environment.portal,
            openURL: environment.openURL
        ))
        await readDevices()
    }

    private enum RowRemoval {
        case stayed
        // With the key device the server had the row hold just before it went.
        case removed(AccountDeviceInfo?)
    }

    // Behind a fresh step-up (core ADR 0051, Step-up). The row stays after saying why.
    private func removeRow(_ row: String, name: String, for removal: PendingRemoval, started: Int) async -> RowRemoval {
        removingRow = row
        defer { removingRow = nil }
        let held: AccountDeviceInfo?
        do {
            held = try await environment.stepUp.run {
                guard started == self.generation else { throw CancellationError() }
                return try await self.environment.flows().removeDeviceRow(device: row)
            }
        } catch {
            // The account changed while the row was going: nothing of the old one is shown.
            guard started == generation else { return .stayed }
            let message: String
            switch StepUpRetry.failure(error) {
            case .canceled?:
                return .stayed
            case .timedOut?:
                Self.logger.notice("The confirmation for a device removal timed out in the browser")
                report(name, AccountKeysText.confirmationTimedOut, retrying: removal)
                return .stayed
            case .failed(let text)?:
                message = text
            case nil:
                message = AccountKeysText.message(for: error)
            }
            Self.logger.error("A device row was not removed: \(LogRedaction.publicDescription(of: error), privacy: .public)")
            report(name, message)
            return .stayed
        }
        guard started == generation else { return .stayed }
        rowRemoved.send(row)
        return .removed(held)
    }

    // An account with end-to-end keys removes its devices only from one that holds them, never in the portal (core ADR
    // 0051, Removals). False when this Mac can't tell.
    func accountHasKeys() async -> Bool {
        guard let flows = await removalFlows() else { return false }
        switch flows.state {
        case .approved, .needsApproval, .locked:
            return true
        case .noKeys, .noDeviceStore, .unknown, .notIncluded, .interactiveSignInRequired:
            return false
        }
    }

    // The key state as a removal reads it. `unknown` means the engine has not read the key kinds yet, so one pass reads
    // them. Nil when there is no key engine to ask.
    private func removalFlows() async -> (service: any AccountKeyFlows, state: KeyStateInfo)? {
        do {
            let service = try await environment.flows()
            let state = try await service.keyState()
            guard state == .unknown else { return (service, state) }
            try await service.syncKeysNow()
            return (service, try await service.keyState())
        } catch {
            Self.logger.notice(
                "No key state for a device removal, so the account removes it: \(LogRedaction.publicDescription(of: error), privacy: .public)"
            )
            return nil
        }
    }

    // Genesis lost to another device's: this Mac asks that one instead.
    func askAfterAnotherDeviceWon() {
        closeSheet()
        askAgain()
    }

    func closeSheet() {
        guard let open = sheet else { return }
        sheet = nil
        sheetClosed(open)
    }

    // Starts again after a request that ended, so it never reuses the one that did.
    func askAgain() {
        closeSheet()
        sheet = .approval(newDeviceFlow(request: nil))
    }

    // A cancel that landed after the other device's approval applied takes it back, which the page says once the
    // sheet is gone.
    private func newDeviceFlow(request: String?) -> AccountApprovalFlow {
        let started = generation
        return AccountApprovalFlow(
            role: .newDevice,
            request: request,
            flows: environment.flows,
            clock: environment.clock
        ) { [weak self] in
            guard let self, started == self.generation else { return }
            self.actionFailure = AccountActionFailure(
                title: String(localized: "Approval Taken Back"),
                message: String(localized: "The other device approved this Mac before you canceled, so TablePro took the approval back. Ask again when you're ready.")
            )
            Task { await self.reload() }
        }
    }

    // The sheet closed, by Done, Cancel or Escape: its flow drops what it held, and the page reads again.
    private func sheetClosed(_ closed: Sheet) {
        switch closed {
        case .recoveryKey(let flow): flow.discard()
        case .approval(let flow): flow.close()
        case .removal(let flow): flow.discard()
        case .recover(let flow): flow.discard()
        }
        Task { await reload() }
    }

    func dismiss(_ notice: AccountKeyNotice) async {
        guard dismissing == nil else { return }
        let started = generation
        dismissing = notice.id
        defer { dismissing = nil }
        do {
            try await environment.flows().dismissKeyNotice(notice: notice.id)
        } catch {
            guard started == generation else { return }
            actionFailure = AccountActionFailure(
                title: String(localized: "Couldn't Dismiss the Notice"),
                message: AccountKeysText.message(for: error)
            )
        }
        await reload()
    }

    // MARK: - Reads

    // Another account's keys, devices and requests are never shown under this one.
    private func forgetAccount() {
        generation += 1
        closeSheet()
        pendingRemoval = nil
        actionFailure = nil
        removalToRetry = nil
        pendingReview = nil
        state = AccountRemote()
        devices = AccountRemote()
        requests = []
        notices = []
        keysPass = .notRun
        checkedJustNow = false
    }

    private func read() async {
        let started = generation
        state.isLoading = true
        do {
            let value = try await environment.flows().keyState()
            guard started == generation else { return }
            state = AccountRemote(value: value)
        } catch {
            guard started == generation else { return }
            state.isLoading = false
            state.failure = AccountKeysText.message(for: error)
            return
        }
        if isApproved {
            await readDevices()
            await readRequests()
        } else {
            devices = AccountRemote()
            requests = []
        }
        await readNotices()
        guard started == generation else { return }
        openPendingReview()
    }

    private func readDevices() async {
        let started = generation
        devices.isLoading = true
        do {
            let value = try await environment.flows().accountDevices()
            guard started == generation else { return }
            devices = AccountRemote(value: value)
        } catch {
            guard started == generation else { return }
            devices.isLoading = false
            devices.failure = AccountKeysText.message(for: error)
        }
    }

    private func readRequests() async {
        let started = generation
        do {
            let value = try await environment.flows().approvalRequests()
            guard started == generation else { return }
            requests = value
        } catch {
            Self.logger.notice(
                "Approval requests did not load: \(LogRedaction.publicDescription(of: error), privacy: .public)"
            )
        }
    }

    // The core keeps its notices until the person dismisses one, so a read that fails keeps what the page showed.
    private func readNotices() async {
        let started = generation
        do {
            let value = try await environment.flows().keyNotices()
            guard started == generation else { return }
            notices = AccountKeyNotices.notices(value)
        } catch {
            Self.logger.notice("Key notices did not load: \(LogRedaction.publicDescription(of: error), privacy: .public)")
        }
    }

    private func report(_ name: String, _ message: String, retrying removal: PendingRemoval? = nil) {
        removalToRetry = removal
        actionFailure = AccountActionFailure(
            title: String(format: String(localized: "Couldn't Remove “%@”"), name),
            message: message,
            offersRetry: removal != nil
        )
    }
}
