//
//  SupportAskCoordinatorTests.swift
//  TableProTests
//

import AppKit
import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct SupportAskCoordinatorTests {
    @MainActor
    final class RecordingPresenter: SupportAskPresenting {
        private(set) var shownDays: [Int] = []
        private(set) var offeredSignIn: [Bool] = []
        private var reply: ((SupportAskAnswerTag) -> Void)?

        var isPresenting: Bool {
            reply != nil
        }

        func present(
            usageDays: Int,
            offersSignIn: Bool,
            on parent: NSWindow,
            answer: @escaping (SupportAskAnswerTag) -> Void
        ) -> Bool {
            shownDays.append(usageDays)
            offeredSignIn.append(offersSignIn)
            reply = answer
            return true
        }

        private(set) var withdrawals = 0

        func withdraw() {
            reply = nil
            withdrawals += 1
        }

        func choose(_ answer: SupportAskAnswerTag) {
            let pending = reply
            reply = nil
            pending?(answer)
        }
    }

    @MainActor
    final class Harness {
        let suite: EphemeralDefaults
        let presenter = RecordingPresenter()
        let window: NSWindow
        let launchedAt = Date(timeIntervalSince1970: 1_793_000_000)
        var now: Date
        var hasPaid = false
        var isRestored = true
        var isSignedIn = false
        var isQueryRunning = false
        private(set) var openedURLs: [URL] = []
        private(set) var signIns = 0
        private(set) var shownReports = 0
        private(set) var reportedAnswers: [SupportAskAnswerTag] = []
        private(set) var coordinator: SupportAskCoordinator!
        let accountChanges = PassthroughSubject<Void, Never>()

        init(
            daysBeforeLaunch: Int,
            windowIdentifier: String = WindowIdentifier.connection,
            presenter: (any SupportAskPresenting)? = nil
        ) throws {
            suite = try EphemeralDefaults()
            now = launchedAt
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = .gmt

            // The launch itself counts as one more day of use.
            suite.defaults.set(daysBeforeLaunch, forKey: UsageDayCounter.Keys.days)
            suite.defaults.set("2026-10-01", forKey: UsageDayCounter.Keys.lastDay)

            window = NSWindow(
                contentRect: NSRect(x: -20_000, y: -20_000, width: 320, height: 200),
                styleMask: [.titled],
                backing: .buffered,
                defer: true
            )
            window.isReleasedWhenClosed = false
            window.identifier = NSUserInterfaceItemIdentifier(windowIdentifier)
            window.orderFront(nil)

            let counter = UsageDayCounter(defaults: suite.defaults, calendar: calendar)
            coordinator = SupportAskCoordinator(
                counter: counter,
                defaults: suite.defaults,
                presenter: presenter ?? self.presenter,
                environment: .init(
                    hasPaid: { [unowned self] in hasPaid },
                    isRestored: { [unowned self] in isRestored },
                    isSignedIn: { [unowned self] in isSignedIn },
                    isQueryRunning: { [unowned self] in isQueryRunning },
                    keyWindow: { [unowned self] in window },
                    isModalSessionRunning: { false },
                    openPricing: { [unowned self] in openedURLs.append($0) },
                    signIn: { [unowned self] in signIns += 1 },
                    reportShown: { [unowned self] in shownReports += 1 },
                    reportAnswer: { [unowned self] in reportedAnswers.append($0) },
                    now: { [unowned self] in now },
                    accountChanges: accountChanges.eraseToAnyPublisher()
                ),
                calendar: calendar,
                clock: ManualClock()
            )
            coordinator.start()
        }

        func advance(days: Int, seconds: TimeInterval = 0) {
            now = now.addingTimeInterval(TimeInterval(days) * 86_400 + seconds)
        }

        func tearDown() {
            window.orderOut(nil)
        }
    }

    @Test("On the 30th day of use, past the launch quiet period, the ask shows on the window in use")
    func asksOnTheThirtiethDay() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }

        harness.advance(days: 0, seconds: 360)
        harness.coordinator.askIfDue()

        #expect(harness.presenter.shownDays == [30])
        #expect(harness.suite.defaults.object(forKey: SupportAskCoordinator.Keys.lastAskedAt) as? Date == harness.now)
    }

    @Test("The 29th day of use asks nothing")
    func waitsBeforeTheThirtiethDay() throws {
        let harness = try Harness(daysBeforeLaunch: 28)
        defer { harness.tearDown() }

        harness.advance(days: 0, seconds: 360)
        harness.coordinator.askIfDue()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("Inside the launch quiet period, or while a query runs, nothing shows")
    func quietMomentsOnly() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }

        harness.advance(days: 0, seconds: 60)
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays.isEmpty)

        harness.advance(days: 0, seconds: 600)
        harness.isQueryRunning = true
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays.isEmpty)

        harness.isQueryRunning = false
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays == [30])
    }

    @Test("Someone the core says has paid is never asked, however many days of use")
    func paidHoldsIt() throws {
        let harness = try Harness(daysBeforeLaunch: 200)
        defer { harness.tearDown() }
        harness.hasPaid = true

        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("A license found while the ask shows takes it away with no answer")
    func paidWhileShownWithdrawsIt() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()

        harness.accountChanges.send(())
        #expect(harness.presenter.withdrawals == 0)

        harness.hasPaid = true
        harness.accountChanges.send(())

        #expect(harness.presenter.withdrawals == 1)
        #expect(!harness.presenter.isPresenting)
        #expect(harness.reportedAnswers.isEmpty)
    }

    @Test("A connection window opened after the first, whose identifier carries a suffix, carries the ask")
    func suffixedConnectionWindowHostsIt() throws {
        let harness = try Harness(daysBeforeLaunch: 29, windowIdentifier: "\(WindowIdentifier.connection)-2")
        defer { harness.tearDown() }

        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()

        #expect(harness.presenter.shownDays == [30])
    }

    @Test("Settings and other utility windows never carry the ask")
    func onlyWorkWindowsHostIt() throws {
        let harness = try Harness(daysBeforeLaunch: 29, windowIdentifier: WindowIdentifier.settings)
        defer { harness.tearDown() }

        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("Buying opens the pricing page tagged app-ask, and the next ask waits 90 days")
    func buyOpensPricingAndWaits() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()

        harness.presenter.choose(.buy)

        let opened = try #require(harness.openedURLs.first)
        let query = URLComponents(url: opened, resolvingAgainstBaseURL: false)?.queryItems
        #expect(query == [URLQueryItem(name: "ref", value: "app-ask")])

        harness.advance(days: 89)
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays == [30])

        harness.advance(days: 1)
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays == [30, 30])
    }

    @Test("Before the account is restored nothing shows, since a customer reads as signed out until then")
    func waitsForTheRestoredAccount() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }
        harness.isRestored = false

        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays.isEmpty)
        #expect(harness.suite.defaults.object(forKey: SupportAskCoordinator.Keys.lastAskedAt) == nil)

        harness.isRestored = true
        harness.coordinator.askIfDue()
        #expect(harness.presenter.shownDays == [30])
    }

    @Test("Signed out, the ask offers Sign In, which opens the sign-in window and nothing else")
    func signInAnswer() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()

        harness.presenter.choose(.signIn)

        #expect(harness.presenter.offeredSignIn == [true])
        #expect(harness.signIns == 1)
        #expect(harness.openedURLs.isEmpty)
        #expect(harness.reportedAnswers == [.signIn])
    }

    @Test("Signed in, the ask offers no Sign In")
    func signedInOffersNoSignIn() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }
        harness.isSignedIn = true
        harness.advance(days: 0, seconds: 600)

        harness.coordinator.askIfDue()

        #expect(harness.presenter.offeredSignIn == [false])
    }

    @Test("Closing the window under the ask answers Not Now once, and the next ask waits 90 days")
    func parentCloseIsNotNow() async throws {
        let presenter = SupportAskSheetPresenter()
        let harness = try Harness(daysBeforeLaunch: 29, presenter: presenter)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()
        #expect(presenter.isPresenting)

        harness.window.close()
        try await waitUntil { !harness.reportedAnswers.isEmpty }

        #expect(harness.reportedAnswers == [.notNow])
        #expect(!presenter.isPresenting)
        #expect(harness.window.attachedSheet == nil)
        #expect(harness.openedURLs.isEmpty)
        #expect(harness.signIns == 0)
        #expect(harness.suite.defaults.object(forKey: SupportAskCoordinator.Keys.lastAskedAt) as? Date == harness.now)
    }

    @Test("The alert sheet leaves its window with no answer when a license turns up")
    func paidWhileShownEndsTheSheet() async throws {
        let presenter = SupportAskSheetPresenter()
        let harness = try Harness(daysBeforeLaunch: 29, presenter: presenter)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()
        #expect(presenter.isPresenting)

        harness.hasPaid = true
        harness.accountChanges.send(())
        try await waitUntil { harness.window.attachedSheet == nil }

        #expect(!presenter.isPresenting)
        #expect(harness.reportedAnswers.isEmpty)
        #expect(harness.openedURLs.isEmpty)
    }

    @Test("Each ask shown and each answer is reported once, and an ask not shown reports nothing")
    func reportsShownAndAnswered() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }

        harness.advance(days: 0, seconds: 60)
        harness.coordinator.askIfDue()
        #expect(harness.shownReports == 0)

        harness.advance(days: 0, seconds: 600)
        harness.coordinator.askIfDue()
        harness.coordinator.askIfDue()
        harness.presenter.choose(.notNow)
        harness.coordinator.askIfDue()

        #expect(harness.shownReports == 1)
        #expect(harness.reportedAnswers == [.notNow])
    }

    @Test("While the sheet is open, no second ask is attempted")
    func oneAskAtATime() throws {
        let harness = try Harness(daysBeforeLaunch: 29)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 600)

        harness.coordinator.askIfDue()
        harness.coordinator.askIfDue()

        #expect(harness.presenter.shownDays == [30])
    }
}
