import AppKit
import Combine
import Foundation
import os
import TableProFFI
import TableProLogRedaction
import UserNotifications

// The in-app prompt for a request, so the notifier's rules run in tests with no alert on screen.
@MainActor
internal protocol ApprovalRequestPrompting: AnyObject {
    // False while another request's prompt is up. `answered` gets true for Approve… and false for Not Now; a request
    // that ended closes its prompt with no answer.
    func prompt(_ request: ApprovalRequestInfo, answered: @escaping @MainActor (Bool) -> Void) -> Bool
    func dismiss(_ request: String)
}

// Another device asking for this account's keys, told once on an approved Mac (core ADR 0109). The core signals a key
// change after a pass that moved the requests, so nothing here polls.
@MainActor
internal final class ApprovalRequestNotifier {
    internal static let shared = ApprovalRequestNotifier()

    internal static let categoryId = "com.TablePro.approvalRequest"
    internal static let identifierPrefix = "com.TablePro.approvalRequest."
    internal static let requestKey = "approvalRequest"
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ApprovalRequests")

    private let makeEnvironment: @MainActor () -> AccountKeysEnvironment
    private let presenter: any UserNotificationPresenting
    private let authorization: NotificationAuthorization
    private let categories: NotificationCategoryRegistry
    private let settings: () -> NotificationSettings
    private let isFrontmost: @MainActor () -> Bool
    private let showsRequests: @MainActor () -> Bool
    private let prompter: any ApprovalRequestPrompting
    private let review: @MainActor (String) -> Void
    private let activations: AnyPublisher<Void, Never>
    private lazy var environment = makeEnvironment()

    // What the last read listed, by request.
    private(set) var open: [String: ApprovalRequestInfo] = [:]
    // Told by a notification or a prompt, or seen on the page, so never told again.
    private var told: Set<String> = []
    private var delivered: Set<String> = []
    // What an earlier run of the app left in Notification Center is read once, before the first read tells anything.
    private var seeded = false
    private var reading: Task<Void, Never>?
    private var readsAgain = false
    private var expiry: Task<Void, Never>?
    // Bumped when the account signs in or out, so a read still out for the old one tells nothing.
    private var generation = 0
    private var changes: Set<AnyCancellable> = []
    private var askedForPermission = false

    internal init(
        environment: @escaping @MainActor () -> AccountKeysEnvironment = { .live },
        presenter: any UserNotificationPresenting = SystemNotificationPresenter.shared,
        authorization: NotificationAuthorization = .shared,
        categories: NotificationCategoryRegistry = .shared,
        settings: (() -> NotificationSettings)? = nil,
        isFrontmost: (@MainActor () -> Bool)? = nil,
        showsRequests: (@MainActor () -> Bool)? = nil,
        prompter: (any ApprovalRequestPrompting)? = nil,
        review: (@MainActor (String) -> Void)? = nil,
        activations: AnyPublisher<Void, Never>? = nil
    ) {
        makeEnvironment = environment
        self.presenter = presenter
        self.authorization = authorization
        self.categories = categories
        self.settings = settings ?? { AppSettingsManager.shared.notifications }
        self.isFrontmost = isFrontmost ?? { NSApp.isActive }
        self.showsRequests = showsRequests ?? { SettingsWindowController.isShowing(.accountEncryption) }
        self.prompter = prompter ?? ApprovalRequestAlert()
        self.review = review ?? { SettingsWindowController.reviewApprovalRequest($0) }
        self.activations = activations ?? NotificationCenter.default
            .publisher(for: NSApplication.didBecomeActiveNotification)
            .map { _ in () }
            .eraseToAnyPublisher()
    }

    // At launch, so a click that starts TablePro reaches its handler.
    internal func setUp() {
        categories.register([UNNotificationCategory(
            identifier: Self.categoryId, actions: [], intentIdentifiers: [], options: []
        )], owner: "approvalRequest")
        NotificationRouter.shared.register(self, forCategory: Self.categoryId)
    }

    // Once sync starts. A launch's first pass that finds a request signals too.
    internal func start() {
        guard changes.isEmpty else { return }
        environment.keyChanges
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in
                Task { await self?.read() }
            }
            .store(in: &changes)
        // The service the new sign-in opens signals its own requests after its first pass.
        environment.accountChanges
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in self?.forgetAccount() }
            .store(in: &changes)
        // A request held while notifications were off is told by the prompt once TablePro comes to the front. Nothing
        // held reads nothing, so an activation never opens a service.
        activations
            .sink { [weak self] in
                guard let self, open.keys.contains(where: { !self.told.contains($0) }) else { return }
                Task { await self.read() }
            }
            .store(in: &changes)
    }

    // One read at a time; a change that lands during one reads again once it ends. A failed read keeps what was told.
    internal func read() async {
        readsAgain = true
        if let reading {
            await reading.value
            return
        }
        let task = Task { [weak self] in
            guard let self else { return }
            while readsAgain {
                readsAgain = false
                await readOnce()
            }
            reading = nil
        }
        reading = task
        await task.value
    }

    private func readOnce() async {
        if !seeded {
            seeded = true
            await seedDelivered()
        }
        let started = generation
        let listed: [ApprovalRequestInfo]
        do {
            let flows = try await environment.flows()
            // Only an approved Mac approves, so one waiting for its own approval lists nothing.
            if case .approved = try await flows.keyState() {
                listed = try await flows.approvalRequests()
            } else {
                listed = []
            }
        } catch {
            Self.logger.notice(
                "Approval requests did not load: \(LogRedaction.publicDescription(of: error), privacy: .public)"
            )
            return
        }
        guard started == generation else { return }
        let now = environment.now()
        let current = listed.filter { Self.expiresAt($0) > now }
        let ids = Set(current.map(\.request))
        for gone in Set(open.keys).union(delivered).subtracting(ids) {
            withdraw(gone)
        }
        open = Dictionary(current.map { ($0.request, $0) }, uniquingKeysWith: { first, _ in first })
        told.formIntersection(ids)
        scheduleExpiry()
        await announce(current.sorted { $0.requestedAtUs > $1.requestedAtUs }, started: started)
    }

    // A request whose prompt waits behind another's is told once that one is answered.
    private func announce(_ requests: [ApprovalRequestInfo], started: Int) async {
        for request in requests where !told.contains(request.request) {
            // A post is a turn away: the account or the request may have changed meanwhile.
            guard started == generation else { return }
            let id = request.request
            guard isOpen(id) else { continue }
            if tellInFront(request) {
                told.insert(id)
                continue
            }
            guard !isFrontmost(), settings().isEnabled else { continue }
            told.insert(id)
            if await post(request, started: started) {
                continue
            }
            told.remove(id)
            // TablePro came to the front meanwhile: the prompt tells it now.
            if started == generation, isOpen(id), tellInFront(request) {
                told.insert(id)
            }
        }
    }

    // Where the person looks: the page lists it, or the prompt asks. False while TablePro is away or another prompt is
    // up.
    private func tellInFront(_ request: ApprovalRequestInfo) -> Bool {
        if showsRequests() {
            return true
        }
        guard isFrontmost() else { return false }
        let id = request.request
        return prompter.prompt(request) { [weak self] approved in
            if approved {
                self?.review(id)
            }
            Task { await self?.read() }
        }
    }

    private func isOpen(_ request: String) -> Bool {
        guard let listed = open[request] else { return false }
        return Self.expiresAt(listed) > environment.now()
    }

    // False when nothing showed, so the prompt tells it once TablePro comes to the front.
    private func post(_ request: ApprovalRequestInfo, started: Int) async -> Bool {
        guard await mayPost() else { return false }
        guard started == generation, isOpen(request.request), settings().isEnabled, !isFrontmost(), !showsRequests()
        else { return false }
        do {
            try await presenter.post(Self.notification(for: request))
        } catch {
            Self.logger.error("Could not post the approval request notification: \(error.publicLogShape, privacy: .public)")
            return false
        }
        delivered.insert(request.request)
        // A request that ended while the post was in flight found nothing to withdraw yet.
        if !isOpen(request.request) {
            withdraw(request.request)
        }
        return true
    }

    // macOS's permission prompt waits on the person, and a read held on it would hold every read after it, the one
    // coming to the front asks for included. So it is asked once in a task of its own, and the answer reads again.
    private func mayPost() async -> Bool {
        let status = await authorization.refresh()
        if status == .notDetermined, !askedForPermission {
            askedForPermission = true
            Task { [weak self, authorization] in
                _ = await authorization.ensureAuthorized()
                await self?.read()
            }
        }
        return status == .authorized
    }

    private func seedDelivered() async {
        let shown = await presenter.deliveredIdentifiers()
            .filter { $0.hasPrefix(Self.identifierPrefix) }
            .map { String($0.dropFirst(Self.identifierPrefix.count)) }
        delivered.formUnion(shown)
        told.formUnion(shown)
    }

    private func withdraw(_ request: String) {
        prompter.dismiss(request)
        guard delivered.remove(request) != nil else { return }
        presenter.removeDelivered(identifiers: [Self.identifier(for: request)])
    }

    // At the earliest expiry the request goes, whatever a read then says, and a read follows for the rest.
    private func scheduleExpiry() {
        expiry?.cancel()
        expiry = nil
        guard let next = open.values.map(Self.expiresAt).min() else { return }
        let wait = max(next.timeIntervalSince(environment.now()), 0)
        let clock = environment.clock
        expiry = Task { [weak self] in
            do {
                try await clock.sleep(for: .milliseconds(Int64((wait * 1_000).rounded(.up))))
            } catch {
                return
            }
            self?.expireDue()
            await self?.read()
        }
    }

    private func expireDue() {
        for request in open.keys where !isOpen(request) {
            open[request] = nil
            told.remove(request)
            withdraw(request)
        }
        scheduleExpiry()
    }

    // Another account's requests are never told under this one.
    private func forgetAccount() {
        generation += 1
        expiry?.cancel()
        expiry = nil
        for request in Set(open.keys).union(delivered) {
            withdraw(request)
        }
        open = [:]
        told = []
    }

    // MARK: - Words

    internal static func identifier(for request: String) -> String {
        identifierPrefix + request
    }

    internal static func expiresAt(_ request: ApprovalRequestInfo) -> Date {
        AccountKeysText.date(microseconds: request.expiresAtUs)
    }

    // The device and when it asked; the words are compared only on the page.
    internal static func title(for request: ApprovalRequestInfo) -> String {
        String(format: String(localized: "Approve “%@”?"), AccountKeysText.deviceName(request.deviceName))
    }

    internal static func message(for request: ApprovalRequestInfo) -> String {
        let asked = AccountKeysText.date(microseconds: request.requestedAtUs).formatted(date: .omitted, time: .shortened)
        return String(
            format: String(localized: "It asked for your keys at %@. Approve it only if you're signing in to it right now."),
            asked
        )
    }

    internal static func notification(for request: ApprovalRequestInfo) -> UNNotificationRequest {
        let content = UNMutableNotificationContent()
        content.title = title(for: request)
        if let platform = AccountKeysText.platform(request.platform) {
            content.subtitle = platform
        }
        content.body = message(for: request)
        content.sound = .default
        content.categoryIdentifier = categoryId
        content.userInfo = [requestKey: request.request]
        return UNNotificationRequest(identifier: identifier(for: request.request), content: content, trigger: nil)
    }
}

extension ApprovalRequestNotifier: NotificationHandling {
    internal func presentationOptions(for notification: UNNotification) -> UNNotificationPresentationOptions {
        [.banner, .list, .sound]
    }

    internal func handle(_ response: UNNotificationResponse) {
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier,
              let request = response.notification.request.content.userInfo[Self.requestKey] as? String else { return }
        review(request)
    }
}

// One alert at a time, on the window in front; the page lists any other request.
@MainActor
internal final class ApprovalRequestAlert: ApprovalRequestPrompting {
    private var showing: (request: String, alert: NSAlert)?

    internal static func alert(for request: ApprovalRequestInfo) -> NSAlert {
        // Another device asks, so it is the request kind: Return approves nothing and Not Now takes Escape.
        AlertHelper.makeAlert(AlertContent(
            title: ApprovalRequestNotifier.title(for: request),
            message: ApprovalRequestNotifier.message(for: request),
            kind: .approval(allow: String(localized: "Approve…"), decline: String(localized: "Not Now")),
            style: .informational
        ))
    }

    internal func prompt(_ request: ApprovalRequestInfo, answered: @escaping @MainActor (Bool) -> Void) -> Bool {
        guard showing == nil else { return false }
        let alert = Self.alert(for: request)
        showing = (request.request, alert)
        // Next turn: an alert run application-modal must not block the read that asked for it.
        Task { @MainActor [weak self] in
            guard let self, showing?.alert === alert else { return }
            AlertHelper.present(alert, in: nil) { [weak self] response in
                guard let self, showing?.alert === alert else { return }
                showing = nil
                answered(response == .alertFirstButtonReturn)
            }
        }
        return true
    }

    internal func dismiss(_ request: String) {
        guard let showing, showing.request == request else { return }
        self.showing = nil
        let window = showing.alert.window
        if let parent = window.sheetParent {
            parent.endSheet(window, returnCode: .cancel)
        } else if NSApp.modalWindow === window {
            NSApp.stopModal(withCode: .cancel)
        }
    }
}
