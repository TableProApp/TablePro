//
//  SignInModelTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct SignInModelTests {
    private struct FailingAuthenticator: WebAuthenticating {
        let error: AccountError

        func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL {
            throw error
        }
    }

    // Answers as FakeAuthenticator does, and counts the cancels that reach the page.
    @MainActor
    private final class AnsweringBrowser: WebAuthenticating {
        private let answer: FakeAuthenticator
        private(set) var cancels = 0
        // Runs as the page answers, before the answer reaches the sign-in.
        var onAnswer: @MainActor () -> Void = {}

        init(server: FakeAccountServer) {
            answer = FakeAuthenticator(server: server)
        }

        func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL {
            let callback = try await answer.authenticate(url: url, callbackScheme: callbackScheme)
            onAnswer()
            return callback
        }

        func cancel() {
            cancels += 1
        }
    }

    @MainActor
    private final class Ended {
        var value = false
    }

    @Test("Signing in from the sheet ends signed in, with the account and its plan")
    func signInSucceeds() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)

        await model.signIn(using: FakeAuthenticator(server: fixture.server))

        #expect(model.phase == .signedIn(email: "ada@m16.example", plan: "Pro, Lifetime"))
        #expect(fixture.access.state.isSignedIn)
    }

    @Test("An account without licenses is on Free")
    func signInWithoutLicenses() async throws {
        let fixture = try AccountFixture()
        await fixture.server.set { $0.licenses = [] }
        let model = SignInModel(services: fixture.services)

        await model.signIn(using: FakeAuthenticator(server: fixture.server))

        #expect(model.phase == .signedIn(email: "ada@m16.example", plan: "Free"))
    }

    @Test("Closing the browser page leaves the sheet as it was, without an error")
    func canceledSignIn() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)

        await model.signIn(using: FailingAuthenticator(error: .canceled))

        #expect(model.phase == .ready)
        #expect(!fixture.access.state.isSignedIn)
    }

    @Test("A sign-in the network stopped says so and can be tried again")
    func failedSignIn() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)
        let error = AccountError.network("offline")

        await model.signIn(using: FailingAuthenticator(error: error))

        #expect(model.phase == .failed(try #require(error.friendlyDescription)))

        await model.signIn(using: FakeAuthenticator(server: fixture.server))
        #expect(model.phase == .signedIn(email: "ada@m16.example", plan: "Pro, Lifetime"))
    }

    @Test("Past the device limit the sheet goes on to the device list once, and Back returns to the summary")
    func deviceLimit() async throws {
        let fixture = try AccountFixture()
        await fixture.server.set { $0.deviceLimitReached = true }
        let model = SignInModel(services: fixture.services)

        await model.signIn(using: FakeAuthenticator(server: fixture.server))

        #expect(model.phase == .deviceLimit)
        #expect(model.showsDevices)
        #expect(model.otherDevices > 0)

        model.showsDevices = false
        model.settle(showsDevices: false)
        #expect(model.phase == .deviceLimit)
        #expect(!model.showsDevices)
    }

    @Test("Removing a device in the list leaves the sheet signed in with the plan")
    func deviceLimitResolved() async throws {
        let fixture = try AccountFixture()
        await fixture.server.set { $0.deviceLimitReached = true }
        let model = SignInModel(services: fixture.services)
        await model.signIn(using: FakeAuthenticator(server: fixture.server))

        try await fixture.services.removeDevice("dev_other")
        model.settle(showsDevices: false)

        #expect(model.phase == .signedIn(email: "ada@m16.example", plan: "Pro, Lifetime"))
        #expect(!model.showsDevices)
    }

    @Test("Cancel while the browser page is open ends the sign-in and keeps nothing")
    func cancelWhileTheBrowserIsOpen() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)
        let browser = OpenBrowser()
        defer { browser.cancel() }

        let signIn = Task { await model.signIn(using: browser) }
        try await waitUntil { browser.isOpen }
        #expect(model.isSigningIn)
        #expect(!model.isFinishing)

        model.cancel()
        try await waitUntil { !model.isSigningIn }
        await signIn.value

        #expect(model.phase == .ready)
        #expect(!fixture.access.state.isSignedIn)
    }

    @Test("Once the browser answered, Cancel no longer stops the sign-in the core is keeping")
    func cancelAfterTheAnswerKeepsTheSignIn() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)
        let exchange = AsyncGate()
        fixture.backend.tokenExchange = exchange
        defer { Task { await exchange.open() } }
        let browser = AnsweringBrowser(server: fixture.server)

        let signIn = Task { await model.signIn(using: browser) }
        try await waitUntil { model.isFinishing }

        model.cancel()
        #expect(browser.cancels == 0, "Cancel reaches no page once the core holds the answer")
        await exchange.open()
        try await waitUntil { !model.isSigningIn }
        await signIn.value

        #expect(model.phase == .signedIn(email: "ada@m16.example", plan: "Pro, Lifetime"))
        #expect(!model.isFinishing)
    }

    @Test("Cancel that lands as the page answers keeps nothing")
    func cancelAsThePageAnswersKeepsNothing() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)
        let browser = AnsweringBrowser(server: fixture.server)
        browser.onAnswer = { [weak model] in model?.cancel() }

        await model.signIn(using: browser)

        #expect(browser.cancels == 1)
        #expect(model.phase == .ready)
        #expect(!model.isFinishing)
        #expect(!fixture.access.state.isSignedIn)
    }

    @Test("Closed while discovery runs, the sheet opens no browser after it")
    func closedDuringDiscoveryOpensNoBrowser() async throws {
        let fixture = try AccountFixture()
        let discovery = AsyncGate()
        fixture.backend.discovery = discovery
        defer { Task { await discovery.open() } }
        let model = SignInModel(services: fixture.services, entersCompanyServer: true)
        model.companyServerAddress = "tablepro.example.com"
        let browser = OpenBrowser()
        defer { browser.cancel() }

        let attempt = Task { await model.signInToCompanyServer(using: browser) }
        try await waitUntil { fixture.backend.discoveryCount == 1 }
        model.cancel()
        await discovery.open()
        try await waitUntil { !model.isSigningIn || browser.isOpen }
        browser.cancel()
        await attempt.value

        #expect(browser.opened == 0)
        #expect(!fixture.access.state.isSignedIn)
    }

    @Test("Once the sheet is closed, no sign-in opens the browser", arguments: [false, true])
    func canceledSheetOpensNoBrowser(companyServer: Bool) async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services, entersCompanyServer: companyServer)
        model.companyServerAddress = "tablepro.example.com"
        let browser = OpenBrowser()
        defer { browser.cancel() }

        model.cancel()
        let ended = Ended()
        let attempt = Task {
            if companyServer {
                await model.signInToCompanyServer(using: browser)
            } else {
                await model.signIn(using: browser)
            }
            ended.value = true
        }
        try await waitUntil { ended.value || browser.isOpen }
        browser.cancel()
        await attempt.value

        #expect(browser.opened == 0)
        #expect(model.server.isProduction, "Nothing is chosen for a sheet that is gone")
        #expect(!fixture.access.state.isSignedIn)
    }

    // MARK: - Use a Company Server

    @Test("Opened on Use a Company Server, the sheet starts at the address with nothing to go back to")
    func opensOnTheAddress() throws {
        let fixture = try AccountFixture()

        let fromPane = SignInModel(services: fixture.services, entersCompanyServer: true)
        #expect(fromPane.entersCompanyServer)
        #expect(fromPane.opensOnCompanyServer)

        let plain = SignInModel(services: fixture.services)
        #expect(!plain.entersCompanyServer)
        plain.showCompanyServer()
        #expect(plain.entersCompanyServer)
        #expect(!plain.opensOnCompanyServer, "Reached from the sign-in step, Back returns there")
    }

    @Test("An address Continue refuses says why under the field, and an empty one says nothing", arguments: [
        ("", false),
        ("   ", false),
        ("http://tablepro.example.com", true),
        ("https://tablepro.example.com/path", true),
        ("https://user@tablepro.example.com", true),
        ("tablepro.example.com", false),
        ("https://tablepro.example.com", false),
        ("http://localhost:8080", false),
    ])
    func addressProblem(address: String, refused: Bool) throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services, entersCompanyServer: true)

        model.companyServerAddress = address

        #expect((model.addressProblem != nil) == refused)
        if refused {
            #expect(model.addressProblem == AccountError.CompanyServerProblem.invalidAddress.description)
            #expect(model.companyServerURL == nil)
        }
    }

    @Test("Use a Company Server runs discovery on the address, then signs in to that server")
    func companyServerSignIn() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)
        model.showCompanyServer()
        model.companyServerAddress = "tablepro.example.com"

        await model.signInToCompanyServer(using: FakeAuthenticator(server: fixture.server))

        #expect(model.server.host == "tablepro.example.com")
        #expect(!model.entersCompanyServer)
        #expect(model.phase == .signedIn(email: "ada@m16.example", plan: nil), "A company server sells no plan to name")
        #expect(fixture.access.state.isSignedIn)
    }

    @Test("An address that is not a TablePro server says so and keeps the form open")
    func companyServerRefused() async throws {
        let fixture = try AccountFixture()
        fixture.backend.refuse("wiki.example.com", with: .notATableProServer)
        let model = SignInModel(services: fixture.services)
        model.showCompanyServer()
        model.companyServerAddress = "https://wiki.example.com"

        await model.signInToCompanyServer(using: FakeAuthenticator(server: fixture.server))

        #expect(model.phase == .failed(AccountError.CompanyServerProblem.notATableProServer.description))
        #expect(model.entersCompanyServer)
        #expect(model.server.isProduction)
        #expect(!fixture.access.state.isSignedIn)
    }

    @Test("A malformed address is refused before anything is asked of the core")
    func malformedAddress() async throws {
        let fixture = try AccountFixture()
        let model = SignInModel(services: fixture.services)
        model.showCompanyServer()
        model.companyServerAddress = "http://tablepro.example.com"

        #expect(model.companyServerURL == nil)
        await model.signInToCompanyServer(using: FakeAuthenticator(server: fixture.server))

        #expect(model.phase == .failed(AccountError.CompanyServerProblem.invalidAddress.description))
        #expect(model.server.isProduction)
    }

    @Test("A server a configuration profile sets offers no other server, and its form never opens")
    func managedServerLocksTheChoice() throws {
        let fixture = try AccountFixture()
        fixture.backend.manage(AccountSettingsContentTests.companyServer)
        fixture.services.loadStoredState()

        let model = SignInModel(services: fixture.services, entersCompanyServer: true)
        model.showCompanyServer()

        #expect(!model.offersOtherServers)
        #expect(!model.entersCompanyServer)
        #expect(model.server.isManaged)
    }

    @Test("A server a configuration profile only defaults to is left for tablepro.app on request")
    func leavesAManagedDefault() async throws {
        let fixture = try AccountFixture()
        let managedDefault = AccountServer(
            apiOrigin: URL(string: "https://tablepro.corp.example")!,
            accountOrigin: URL(string: "https://tablepro.corp.example")!,
            host: "tablepro.corp.example",
            isProduction: false,
            isManaged: true,
            othersAllowed: true
        )
        fixture.backend.manage(managedDefault)
        fixture.services.loadStoredState()
        let model = SignInModel(services: fixture.services)
        #expect(model.server == managedDefault)

        await model.useTableProServer()

        #expect(model.server.isProduction)
        #expect(model.phase == .ready)
    }

    @Test("Back on tablepro.app after a company server, the sheet signs in there again")
    func backToTableProServer() async throws {
        let fixture = try AccountFixture()
        try await fixture.services.chooseServer(URL(string: "https://tablepro.example.com")!)
        let model = SignInModel(services: fixture.services)
        #expect(!model.server.isProduction)

        await model.useTableProServer()

        #expect(model.server.isProduction)
        #expect(model.phase == .ready)
    }
}
