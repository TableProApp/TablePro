//
//  SupportAskCoordinator.swift
//  TablePro
//

import AppKit
import Combine
import os
import TableProFFI

/// Counts days of use and finished queries, and puts the license ask on the window a query just
/// finished in when the core says it is due and the moment is quiet. The core owns who is asked,
/// when and what the answers are, so every app asks the same people on the same days; this decides
/// only the window and the moment.
///
/// It looks only after a query finished without an error, a natural break in the work, and then
/// only once the person has stopped typing and clicking. It never polls: a look that finds them
/// still busy tries a few more times, then waits for the next finished query.
@MainActor
internal final class SupportAskCoordinator {
    struct Environment {
        var hasPaid: () -> Bool
        // Until the core has read the last run's sign-in, a customer reads as signed out with no license.
        var isRestored: () -> Bool
        var isSignedIn: () -> Bool
        var isQueryRunning: () -> Bool
        var secondsSinceInput: () -> TimeInterval
        var keyWindow: () -> NSWindow?
        var isModalSessionRunning: () -> Bool
        var openPricing: (URL) -> Void
        var signIn: () -> Void
        var reportShown: () -> Void
        var reportAnswer: (SupportAskAnswerTag) -> Void
        var now: () -> Date
        // Each change of the account, after which someone asked may turn out to have paid.
        var accountChanges: AnyPublisher<Void, Never>
    }

    // Typing that goes on past this many idle periods is work the ask should not interrupt.
    static let quietAttempts = 3

    private enum Look {
        case done
        case notQuiet
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "SupportAsk")

    private let store: SupportAskStore
    private let presenter: any SupportAskPresenting
    private let environment: Environment
    private let clock: any Clock<Duration>

    private var launchedAt: Date?
    private var subscriptions: Set<AnyCancellable> = []
    private var pendingLook: Task<Void, Never>?
    private weak var queryWindow: NSWindow?

    init(
        store: SupportAskStore,
        presenter: any SupportAskPresenting,
        environment: Environment,
        clock: any Clock<Duration> = ContinuousClock()
    ) {
        self.store = store
        self.presenter = presenter
        self.environment = environment
        self.clock = clock
    }

    func start() {
        guard launchedAt == nil else { return }
        launchedAt = environment.now()
        store.recordUse(at: environment.now())

        let center = NotificationCenter.default
        center.publisher(for: NSApplication.didBecomeActiveNotification)
            .sink { [weak self] _ in self?.recordUse() }
            .store(in: &subscriptions)
        // Posted when the date rolls over while the app runs, from whichever thread noticed.
        center.publisher(for: .NSCalendarDayChanged)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.dayChanged() }
            .store(in: &subscriptions)
        environment.accountChanges
            .sink { [weak self] _ in self?.accountChanged() }
            .store(in: &subscriptions)
    }

    /// A query in `window` finished without an error. It counts toward the first ask, and the look
    /// waits one idle period so the ask never lands under the next keystroke. Returns the look,
    /// which a newer finished query replaces; nil before `start`, as nothing is counted then.
    @discardableResult
    func queryFinished(in window: NSWindow?) -> Task<Void, Never>? {
        guard launchedAt != nil else { return nil }
        store.recordQuery()
        queryWindow = window

        pendingLook?.cancel()
        let idle = Duration.seconds(supportAskTiming().inputIdleSeconds)
        let look = Task { [weak self, clock] in
            for _ in 0..<SupportAskCoordinator.quietAttempts {
                do {
                    try await clock.sleep(for: idle)
                } catch {
                    return
                }
                guard let self, self.lookNow() == .notQuiet else { return }
            }
        }
        pendingLook = look
        return look
    }

    /// Each check is cheap, and the first that fails ends the look.
    private func lookNow() -> Look {
        guard let launchedAt, !presenter.isPresenting, environment.isRestored() else { return .done }
        let now = environment.now()
        guard store.isDue(hasPaid: environment.hasPaid(), at: now) else { return .done }
        guard supportAskIsQuiet(
            secondsSinceLaunch: now.timeIntervalSince(launchedAt),
            secondsSinceInput: environment.secondsSinceInput(),
            busy: environment.isQueryRunning()
        ) else { return .notQuiet }
        // The window the query ran in, and only while the person is still in it.
        guard !environment.isModalSessionRunning(),
              let window = queryWindow,
              environment.keyWindow() === window,
              Self.canHostAsk(window) else { return .done }

        let presented = presenter.present(
            usageDays: store.usageDays,
            offersSignIn: !environment.isSignedIn(),
            on: window
        ) { [weak self] answer in
            self?.record(answer)
        }
        guard presented else { return .done }
        store.recordAsk(at: now)
        environment.reportShown()
        Self.logger.info("Showed the license ask after \(self.store.usageDays, privacy: .public) days of use")
        return .done
    }

    /// Only a window someone works in carries the ask: a connection, a data file or the welcome
    /// window. Settings, the Support window and other utility windows never do.
    static func canHostAsk(_ window: NSWindow) -> Bool {
        let identifier = window.identifier?.rawValue
        let isWorkWindow = ConnectionWindowIdentity.isPrimaryWindow(identifier)
            || ConnectionWindowIdentity.isDataFileWindow(identifier)
            || ConnectionWindowIdentity.isWelcomeWindow(identifier)
        return isWorkWindow
            && window.isVisible
            && !window.isMiniaturized
            && window.attachedSheet == nil
            && window.sheetParent == nil
    }

    // kCGAnyInputEventType: any key press, click or scroll in this login session.
    static func secondsSinceLastInput() -> TimeInterval {
        guard let anyInput = CGEventType(rawValue: ~0) else { return 0 }
        return CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: anyInput)
    }

    private func record(_ answer: SupportAskAnswerTag) {
        environment.reportAnswer(answer)
        switch answer {
        case .buy:
            environment.openPricing(SupportLinks.pricing(.ask))
        case .signIn:
            environment.signIn()
        case .notNow:
            break
        }
    }

    // A sign-in from Settings while the ask shows can name a license: nobody who paid is left looking at it.
    private func accountChanged() {
        guard presenter.isPresenting, environment.hasPaid() else { return }
        presenter.withdraw()
    }

    private func recordUse() {
        store.recordUse(at: environment.now())
    }

    private func dayChanged() {
        guard NSApp.isActive else { return }
        recordUse()
    }
}

extension SupportAskCoordinator {
    static let shared = SupportAskCoordinator(store: .shared, presenter: SupportAskSheetPresenter(), environment: .live)
}

extension SupportAskCoordinator.Environment {
    @MainActor static var live: SupportAskCoordinator.Environment {
        SupportAskCoordinator.Environment(
            hasPaid: { FeatureAccess.shared.state.hasPaid },
            isRestored: { FeatureAccess.shared.state.isRestored },
            isSignedIn: { FeatureAccess.shared.state.isSignedIn },
            isQueryRunning: { MainContentCoordinator.isAnyQueryRunning },
            secondsSinceInput: { SupportAskCoordinator.secondsSinceLastInput() },
            keyWindow: { NSApp.keyWindow },
            isModalSessionRunning: { NSApp.modalWindow != nil },
            openPricing: { url in
                Telemetry.shared.upgradeClicked(from: .ask)
                NSWorkspace.shared.open(url)
            },
            signIn: { WindowOpener.shared.openAccountSignIn() },
            reportShown: { Telemetry.shared.supportAskShown() },
            reportAnswer: { Telemetry.shared.supportAskAnswered($0) },
            now: { Date() },
            accountChanges: AppEvents.shared.licenseStatusDidChange.eraseToAnyPublisher()
        )
    }
}
