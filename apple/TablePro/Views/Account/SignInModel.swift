//
//  SignInModel.swift
//  TablePro
//

import Combine
import Foundation

// The sign-in sheet (clients.md, First launch), for tablepro.app or a company server. The core signs in, registers
// this Mac and fetches the entitlement; this keeps what the sheet shows.
@MainActor
internal final class SignInModel: ObservableObject {
    enum Phase: Equatable {
        case ready
        case signingIn
        case failed(String)
        case signedIn(email: String?, plan: String?)
        case deviceLimit
    }

    @Published private(set) var phase: Phase = .ready
    // The device list, a step of the sheet rather than a sheet on it.
    @Published var showsDevices = false
    @Published var entersCompanyServer: Bool
    @Published var companyServerAddress = ""
    @Published private(set) var server: AccountServer
    // The browser answered and the core is keeping the sign-in: past this point Cancel could close the sheet but not
    // stop it.
    @Published private(set) var isFinishing = false

    let services: AccountServices
    // Opened from Use a Company Server…, so its address step has nothing to go back to.
    let opensOnCompanyServer: Bool
    private var authenticator: (any WebAuthenticating)?
    private var isCanceled = false
    private var serverObserver: AnyCancellable?

    init(services: AccountServices, entersCompanyServer: Bool = false) {
        self.services = services
        let server = services.server
        self.server = server
        let entersCompanyServer = entersCompanyServer && Self.offersOtherServers(server)
        self.entersCompanyServer = entersCompanyServer
        opensOnCompanyServer = entersCompanyServer
        serverObserver = services.access.$state
            .map(\.server)
            .removeDuplicates()
            .sink { [weak self] server in self?.server = server }
    }

    var isSigningIn: Bool {
        phase == .signingIn
    }

    // A configuration profile that bars other servers leaves nothing to choose; one that only names a server makes it
    // the default the person may leave.
    var offersOtherServers: Bool {
        Self.offersOtherServers(server)
    }

    var companyServerURL: URL? {
        CompanyServerAddress.parse(companyServerAddress)
    }

    // Said under the field once something is typed, so a Continue that stays off explains itself.
    var addressProblem: String? {
        let typed = companyServerAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty, companyServerURL == nil else { return nil }
        return AccountError.CompanyServerProblem.invalidAddress.description
    }

    var failure: String? {
        guard case .failed(let message) = phase else { return nil }
        return message
    }

    func signIn(using authenticator: some WebAuthenticating) async {
        guard phase != .signingIn, !isCanceled else { return }
        phase = .signingIn
        let watched = AnswerWatch(authenticator) { [weak self] in self?.isFinishing = true }
        self.authenticator = watched
        defer {
            watched.close()
            self.authenticator = nil
            isFinishing = false
        }
        do throws(AccountError) {
            try await services.signIn(using: watched)
        } catch {
            // Closing the browser page or declining on the confirmation screen leaves the sheet as it was.
            phase = error.friendlyDescription.map(Phase.failed) ?? .ready
            return
        }
        settle(showsDevices: true)
    }

    // Continue on Use a Company Server: discovery and the license check run first, then the browser sign-in.
    func signInToCompanyServer(using authenticator: some WebAuthenticating) async {
        guard phase != .signingIn, !isCanceled else { return }
        guard let url = companyServerURL else {
            phase = .failed(AccountError.CompanyServerProblem.invalidAddress.description)
            return
        }
        phase = .signingIn
        do throws(AccountError) {
            try await services.chooseServer(url)
        } catch {
            phase = error.friendlyDescription.map(Phase.failed) ?? .ready
            return
        }
        entersCompanyServer = false
        phase = .ready
        // Canceled while discovery ran: the browser never opens for a sheet that is gone.
        guard !isCanceled else { return }
        await signIn(using: authenticator)
    }

    func useTableProServer() async {
        guard phase != .signingIn else { return }
        phase = .signingIn
        do throws(AccountError) {
            // Nil would fall back to a server a configuration profile sets as the default.
            try await services.chooseServer(AccountServer.production.apiOrigin)
        } catch {
            phase = error.friendlyDescription.map(Phase.failed) ?? .ready
            return
        }
        phase = .ready
    }

    // Cancel, or Escape, while the browser is open: the session ends and the core answers canceled, so nothing is kept.
    func cancel() {
        guard !isFinishing else { return }
        isCanceled = true
        authenticator?.cancel()
    }

    func showCompanyServer() {
        guard offersOtherServers else { return }
        if phase != .signingIn {
            phase = .ready
        }
        entersCompanyServer = true
    }

    func cancelCompanyServer() {
        if phase != .signingIn {
            phase = .ready
        }
        entersCompanyServer = false
    }

    // After sign-in, and again once the device list frees a slot or goes Back.
    func settle(showsDevices: Bool) {
        let state = services.access.state
        if case .deviceLimitReached = state.refresh {
            phase = .deviceLimit
            self.showsDevices = showsDevices
            return
        }
        self.showsDevices = false
        let entitlement = state.entitlement
        phase = .signedIn(
            email: entitlement?.email,
            plan: state.server.isProduction ? entitlement.map(Self.planSummary) : nil
        )
    }

    var otherDevices: Int {
        guard case .deviceLimitReached(let holders) = services.access.state.refresh else { return 0 }
        return holders.count
    }

    static func planSummary(_ entitlement: Entitlement) -> String {
        guard let license = entitlement.licenses.first else {
            return String(localized: "Free")
        }
        let plan = AccountCodes.planName(license.plan)
        guard let cycle = AccountCodes.cycleName(license.cycle) else { return plan }
        return String(format: String(localized: "%@, %@"), plan, cycle)
    }

    private static func offersOtherServers(_ server: AccountServer) -> Bool {
        server.othersAllowed
    }
}

// Notes the browser's answer, after which the core finishes the sign-in whatever the sheet does.
@MainActor
private final class AnswerWatch: WebAuthenticating {
    private let inner: any WebAuthenticating
    private let answered: @MainActor () -> Void
    private var isOpen = true

    init(_ inner: any WebAuthenticating, answered: @escaping @MainActor () -> Void) {
        self.inner = inner
        self.answered = answered
    }

    func authenticate(url: URL, callbackScheme: String) async throws(AccountError) -> URL {
        let callback = try await inner.authenticate(url: url, callbackScheme: callbackScheme)
        // The page can answer just as Cancel lands, or after the sign-in gave up on it: neither answer is kept.
        guard isOpen else { throw .canceled }
        answered()
        return callback
    }

    func cancel() {
        isOpen = false
        inner.cancel()
    }

    func close() {
        isOpen = false
    }
}

// What opens the sheet: Settings > Account, or Use a Company Server… on it.
internal struct SignInRequest: Identifiable, Equatable {
    let id = UUID()
    var entersCompanyServer = false
}
