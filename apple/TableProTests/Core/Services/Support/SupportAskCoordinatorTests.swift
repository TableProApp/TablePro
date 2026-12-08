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
        private(set) var withdrawals = 0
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
        let clock = ManualClock()
        let store: SupportAskStore
        let launchedAt = Date(timeIntervalSince1970: 1_793_000_000)
        var now: Date
        var hasPaid = false
        var isRestored = true
        var isSignedIn = false
        var isQueryRunning = false
        var secondsSinceInput: TimeInterval = 10
        var keyIsQueryWindow = true
        private(set) var openedURLs: [URL] = []
        private(set) var signIns = 0
        private(set) var shownReports = 0
        private(set) var reportedAnswers: [SupportAskAnswerTag] = []
        private(set) var coordinator: SupportAskCoordinator!
        let accountChanges = PassthroughSubject<Void, Never>()

        /// The launch counts one more day of use, and one more finished query is the next one run.
        init(
            daysBeforeLaunch: Int,
            queriesBefore: Int,
            windowIdentifier: String = WindowIdentifier.connection,
            presenter: (any SupportAskPresenting)? = nil,
            configure: (UserDefaults) -> Void = { _ in },
            starts: Bool = true
        ) throws {
            suite = try EphemeralDefaults()
            now = launchedAt
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = .gmt

            suite.defaults.set(daysBeforeLaunch, forKey: SupportAskStore.Keys.usageDays)
            suite.defaults.set("2026-10-01", forKey: SupportAskStore.Keys.lastUsageDay)
            suite.defaults.set(queriesBefore, forKey: SupportAskStore.Keys.completedQueries)
            configure(suite.defaults)

            window = NSWindow(
                contentRect: NSRect(x: -20_000, y: -20_000, width: 320, height: 200),
                styleMask: [.titled],
                backing: .buffered,
                defer: true
            )
            window.isReleasedWhenClosed = false
            window.identifier = NSUserInterfaceItemIdentifier(windowIdentifier)
            window.orderFront(nil)

            store = SupportAskStore(defaults: suite.defaults, calendar: calendar)
            coordinator = SupportAskCoordinator(
                store: store,
                presenter: presenter ?? self.presenter,
                environment: .init(
                    account: { [unowned self] in AccountState(isSignedIn: isSignedIn, isRestored: isRestored, hasPaid: hasPaid) },
                    isQueryRunning: { [unowned self] in isQueryRunning },
                    secondsSinceInput: { [unowned self] in secondsSinceInput },
                    keyWindow: { [unowned self] in keyIsQueryWindow ? window : nil },
                    isModalSessionRunning: { false },
                    openPurchase: { [unowned self] in openedURLs.append($0) },
                    signIn: { [unowned self] in signIns += 1 },
                    reportShown: { [unowned self] in shownReports += 1 },
                    reportAnswer: { [unowned self] in reportedAnswers.append($0) },
                    now: { [unowned self] in now },
                    accountChanges: accountChanges.eraseToAnyPublisher()
                ),
                clock: clock
            )
            if starts {
                coordinator.start()
            }
        }

        /// On the 7th day of use, the 10th query away, past the launch quiet period.
        static func ready(
            windowIdentifier: String = WindowIdentifier.connection,
            presenter: (any SupportAskPresenting)? = nil
        ) throws -> Harness {
            let harness = try Harness(
                daysBeforeLaunch: 6,
                queriesBefore: 9,
                windowIdentifier: windowIdentifier,
                presenter: presenter
            )
            harness.advance(days: 0, seconds: 180)
            return harness
        }

        func advance(days: Int, seconds: TimeInterval = 0) {
            now = now.addingTimeInterval(TimeInterval(days) * 86_400 + seconds)
        }

        /// A query finishes, and each idle period the look waits for passes. `idleChecks` is how
        /// many looks the case expects: one unless the moment is not quiet, then every attempt.
        func finishQuery(idleChecks: Int = 1) async {
            guard let look = coordinator.queryFinished(in: window) else { return }
            for _ in 0..<idleChecks {
                await clock.waitUntilSleeping()
                clock.advance(by: .seconds(supportAskTiming().inputIdleSeconds))
            }
            await look.value
        }

        func tearDown() {
            window.orderOut(nil)
        }
    }

    @Test("On the 7th day, once the 10th query finished and the person paused, the ask shows on its window")
    func asksAfterTheTenthQueryOnTheSeventhDay() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }

        await harness.finishQuery()

        #expect(harness.presenter.shownDays == [7])
        let defaults = harness.suite.defaults
        #expect(defaults.object(forKey: SupportAskStore.Keys.lastAskedAt) as? Date == harness.now)
        #expect(defaults.stringArray(forKey: SupportAskStore.Keys.askedDays) == ["2026-10-26"])
        #expect(defaults.object(forKey: SupportAskStore.Keys.completedQueries) as? Int == 10)
    }

    @Test("Before the 7th day of use nothing shows, however many queries finished")
    func waitsForTheSeventhDay() async throws {
        let harness = try Harness(daysBeforeLaunch: 5, queriesBefore: 50)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 180)

        await harness.finishQuery()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("Before the 10th finished query nothing shows, however many days of use")
    func waitsForTheTenthQuery() async throws {
        let harness = try Harness(daysBeforeLaunch: 20, queriesBefore: 8)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 180)

        await harness.finishQuery()
        #expect(harness.presenter.shownDays.isEmpty)

        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [21])
    }

    @Test("Before start, a finished query counts nothing and looks for nothing")
    func countsNothingBeforeStart() throws {
        let harness = try Harness(daysBeforeLaunch: 6, queriesBefore: 9, starts: false)
        defer { harness.tearDown() }

        #expect(harness.coordinator.queryFinished(in: harness.window) == nil)
        #expect(harness.store.state.completedQueries == 9)
    }

    @Test("In the first two minutes after launch nothing shows")
    func launchQuietPeriod() async throws {
        let harness = try Harness(daysBeforeLaunch: 6, queriesBefore: 9)
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 60)

        await harness.finishQuery(idleChecks: SupportAskCoordinator.quietAttempts)
        #expect(harness.presenter.shownDays.isEmpty)

        harness.advance(days: 0, seconds: 120)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7])
    }

    @Test("While the person keeps typing, the look tries a few idle periods, then waits for the next query")
    func recentInputHoldsIt() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.secondsSinceInput = 0.5

        await harness.finishQuery(idleChecks: SupportAskCoordinator.quietAttempts)

        #expect(harness.presenter.shownDays.isEmpty)
        #expect(harness.clock.pendingSleeperCount == 0)

        harness.secondsSinceInput = 5
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7])
    }

    @Test("A pause after a burst of typing gets the ask on the next idle period")
    func pauseAfterTypingAsks() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.secondsSinceInput = 0.5
        let idle = Duration.seconds(supportAskTiming().inputIdleSeconds)
        let look = try #require(harness.coordinator.queryFinished(in: harness.window))

        await harness.clock.waitUntilSleeping()
        harness.clock.advance(by: idle)
        // Sleeping again is the look that found the person still typing.
        await harness.clock.waitUntilSleeping()
        #expect(harness.presenter.shownDays.isEmpty)

        harness.secondsSinceInput = 3
        harness.clock.advance(by: idle)
        await look.value

        #expect(harness.presenter.shownDays == [7])
    }

    @Test("While a query runs nothing shows")
    func runningQueryHoldsIt() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.isQueryRunning = true

        await harness.finishQuery(idleChecks: SupportAskCoordinator.quietAttempts)

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("Someone the core says has paid is never asked")
    func paidHoldsIt() async throws {
        let harness = try Harness(daysBeforeLaunch: 200, queriesBefore: 500)
        defer { harness.tearDown() }
        harness.hasPaid = true
        harness.advance(days: 0, seconds: 600)

        await harness.finishQuery()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("Before the account is restored nothing shows, since a customer reads as signed out until then")
    func waitsForTheRestoredAccount() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.isRestored = false

        await harness.finishQuery()
        #expect(harness.presenter.shownDays.isEmpty)
        #expect(harness.suite.defaults.object(forKey: SupportAskStore.Keys.lastAskedAt) == nil)

        harness.isRestored = true
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7])
    }

    @Test("Once the person moved to another window, the ask waits for a query there")
    func onlyTheQueryWindowWhileKey() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.keyIsQueryWindow = false

        await harness.finishQuery()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("A connection window opened after the first, whose identifier carries a suffix, carries the ask")
    func suffixedConnectionWindowHostsIt() async throws {
        let harness = try Harness.ready(windowIdentifier: "\(WindowIdentifier.connection)-2")
        defer { harness.tearDown() }

        await harness.finishQuery()

        #expect(harness.presenter.shownDays == [7])
    }

    @Test("Settings and other utility windows never carry the ask")
    func onlyWorkWindowsHostIt() async throws {
        let harness = try Harness.ready(windowIdentifier: WindowIdentifier.settings)
        defer { harness.tearDown() }

        await harness.finishQuery()

        #expect(harness.presenter.shownDays.isEmpty)
    }

    @Test("The second ask comes 14 days after the first and 5 more days of use, later ones 90 days apart")
    func askSpacing() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        await harness.finishQuery()
        harness.presenter.choose(.buy)
        #expect(harness.presenter.shownDays == [7])

        for _ in 1...4 {
            harness.advance(days: 1)
            harness.store.recordUse(at: harness.now)
        }
        harness.advance(days: 9)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7], "13 days after the first")

        harness.advance(days: 1)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7], "14 days, but only 4 more days of use")

        harness.store.recordUse(at: harness.now)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7, 12])
        harness.presenter.choose(.notNow)

        harness.advance(days: 89)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7, 12])

        harness.advance(days: 1)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7, 12, 12])
        #expect(harness.suite.defaults.stringArray(forKey: SupportAskStore.Keys.askedDays)?.count == 3)
    }

    @Test("An ask an earlier build made reads as the first ask, so the next waits the 14 days")
    func earlierBuildsAskIsTheFirst() async throws {
        let launchedAt = Date(timeIntervalSince1970: 1_793_000_000)
        let harness = try Harness(daysBeforeLaunch: 40, queriesBefore: 100) { defaults in
            defaults.set(launchedAt.addingTimeInterval(-10 * 86_400), forKey: SupportAskStore.Keys.lastAskedAt)
        }
        defer { harness.tearDown() }
        harness.advance(days: 0, seconds: 180)

        await harness.finishQuery()
        #expect(harness.presenter.shownDays.isEmpty)

        harness.advance(days: 4)
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [41])
    }

    @Test("Signed out, buying opens the pricing page tagged app-ask")
    func buyOpensPricing() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        await harness.finishQuery()

        harness.presenter.choose(.buy)

        let opened = try #require(harness.openedURLs.first)
        let query = URLComponents(url: opened, resolvingAgainstBaseURL: false)?.queryItems
        #expect(query == [URLQueryItem(name: "ref", value: "app-ask")])
        #expect(harness.reportedAnswers == [.buy])
    }

    @Test("Signed in, buying opens the portal's checkout for the account, tagged app-ask")
    func signedInBuyOpensTheAccountCheckout() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.isSignedIn = true
        await harness.finishQuery()

        let checkout = try #require(URL(string: "https://account.tablepro.app/buy?utm_source=app-ask"))

        harness.presenter.choose(.buy)

        #expect(harness.openedURLs == [checkout])
        #expect(harness.reportedAnswers == [.buy])
    }

    @Test("Signed out, the ask offers Sign In, which opens the sign-in sheet and nothing else")
    func signInAnswer() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        await harness.finishQuery()

        harness.presenter.choose(.signIn)

        #expect(harness.presenter.offeredSignIn == [true])
        #expect(harness.signIns == 1)
        #expect(harness.openedURLs.isEmpty)
        #expect(harness.reportedAnswers == [.signIn])
    }

    @Test("Signed in, the ask offers no Sign In")
    func signedInOffersNoSignIn() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        harness.isSignedIn = true

        await harness.finishQuery()

        #expect(harness.presenter.offeredSignIn == [false])
    }

    @Test("A license found while the ask shows takes it away with no answer")
    func paidWhileShownWithdrawsIt() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }
        await harness.finishQuery()

        harness.accountChanges.send(())
        #expect(harness.presenter.withdrawals == 0)

        harness.hasPaid = true
        harness.accountChanges.send(())

        #expect(harness.presenter.withdrawals == 1)
        #expect(!harness.presenter.isPresenting)
        #expect(harness.reportedAnswers.isEmpty)
    }

    @Test("Closing the window under the ask answers Not Now once")
    func parentCloseIsNotNow() async throws {
        let presenter = SupportAskSheetPresenter()
        let harness = try Harness.ready(presenter: presenter)
        defer { harness.tearDown() }
        await harness.finishQuery()
        #expect(presenter.isPresenting)

        harness.window.close()
        try await waitUntil { !harness.reportedAnswers.isEmpty }

        #expect(harness.reportedAnswers == [.notNow])
        #expect(!presenter.isPresenting)
        #expect(harness.window.attachedSheet == nil)
        #expect(harness.openedURLs.isEmpty)
        #expect(harness.signIns == 0)
        #expect(harness.suite.defaults.object(forKey: SupportAskStore.Keys.lastAskedAt) as? Date == harness.now)
    }

    @Test("The alert sheet leaves its window with no answer when a license turns up")
    func paidWhileShownEndsTheSheet() async throws {
        let presenter = SupportAskSheetPresenter()
        let harness = try Harness.ready(presenter: presenter)
        defer { harness.tearDown() }
        await harness.finishQuery()
        #expect(presenter.isPresenting)

        harness.hasPaid = true
        harness.accountChanges.send(())
        try await waitUntil { harness.window.attachedSheet == nil }

        #expect(!presenter.isPresenting)
        #expect(harness.reportedAnswers.isEmpty)
        #expect(harness.openedURLs.isEmpty)
    }

    @Test("Each ask shown and each answer is reported once, and no second ask comes while one shows")
    func reportsShownAndAnsweredOnce() async throws {
        let harness = try Harness.ready()
        defer { harness.tearDown() }

        await harness.finishQuery()
        await harness.finishQuery()
        #expect(harness.presenter.shownDays == [7])

        harness.presenter.choose(.notNow)
        await harness.finishQuery()

        #expect(harness.shownReports == 1)
        #expect(harness.reportedAnswers == [.notNow])
    }
}
