import Combine
import Foundation
import TableProHTTP
import TableProUIModels

internal struct AccountRemote<Value: Equatable>: Equatable {
    var value: Value?
    var isLoading = false
    var failure: String?
}

internal struct AccountActionFailure: Equatable, Identifiable {
    let title: String
    let message: String
    // The same action can run again from the alert, as after a confirmation in the browser that timed out.
    var offersRetry = false

    var id: String { title + message }

    var presentation: ErrorPresentation {
        ErrorPresentation(title: title, message: message, actions: offersRetry ? [.retry] : [])
    }
}

internal struct AccountSignOutConfirmation: Equatable {
    // The Team Library edits the team has not taken yet, read just before the question; nil when they could not be
    // read, so the question still offers Upload unless the reason rules every upload out.
    let teamChanges: [String]?
    var uploadFailure: TeamLibraryFailure?
    let removesOfflineFile: Bool
    // Sign Out erases this Mac's end-to-end keys, so it needs approval again after the next sign-in.
    var erasesKeys = false
    // Why `teamChanges` could not be read.
    var listFailure: TeamLibraryFailure?
    // `teamChanges` are all to teams this account lost.
    var changesAreLost = false
    // Queries edited together whose last typing never reached the others; nil when they could not be read.
    var liveTexts: Int? = 0

    // Edits that could not be read may still be there.
    private var mayHoldTeamChanges: Bool {
        teamChanges.map { !$0.isEmpty } ?? true
    }

    // With this Mac's sync data unreadable no upload can run, so there is nothing to ask.
    private var uploadIsPossible: Bool {
        teamChanges != nil ? !changesAreLost : listFailure != .stateUnreadable
    }

    var asksAboutTeamChanges: Bool {
        mayHoldTeamChanges && uploadIsPossible
    }

    var discardsSomething: Bool {
        mayHoldTeamChanges || removesOfflineFile || erasesKeys || liveTexts != 0
    }

    var message: String {
        var sentences = [String(localized: "Paid features stop on this Mac until you sign in again.")]
        if let teamChanges, changesAreLost {
            sentences.append(TeamLibraryUnsentChanges.lost(teamChanges))
        } else if let teamChanges, !teamChanges.isEmpty {
            sentences.append(TeamLibraryUnsentChanges.message(teamChanges, failure: uploadFailure))
        } else if teamChanges == nil, !uploadIsPossible {
            sentences.append(String(
                localized: "TablePro couldn't read this Mac's sync data for the account, so no Team Library change can be uploaded. Signing out discards any there are."
            ))
        } else if teamChanges == nil {
            if let uploadFailure {
                sentences.append(String(
                    format: String(localized: "The upload did not finish. %@"),
                    TeamLibraryPublishing.failureText(uploadFailure)
                ))
            }
            sentences.append(String(localized: "TablePro couldn't list the Team Library changes not uploaded yet. Discarding loses any there are."))
        }
        if let liveTexts, liveTexts > 0 {
            sentences.append(String(localized: "Text you typed while editing a query together hasn't reached the others. Signing out discards it."))
        } else if liveTexts == nil {
            sentences.append(String(localized: "TablePro couldn't check whether all you typed while editing together has reached the others. Signing out discards the rest."))
        }
        if removesOfflineFile {
            sentences.append(String(localized: "The imported offline file is removed."))
        }
        if erasesKeys {
            sentences.append(String(localized: "This Mac's encryption keys are erased, so after you sign in again another device or your recovery key approves it."))
        }
        return sentences.joined(separator: " ")
    }
}

@MainActor
internal final class AccountSettingsModel: ObservableObject {
    enum Activity: Equatable {
        case signingIn
        case signingOut
        case checking
        case removing(String)
        case importing
        case usingKey
        case choosingServer
    }

    struct Loader {
        var profile: @MainActor () async throws(AccountError) -> AccountProfile
        var devices: @MainActor () async throws(AccountError) -> [AccountDevice]

        static func live(_ services: AccountServices) -> Loader {
            Loader(
                profile: { () async throws(AccountError) -> AccountProfile in try await services.fetchProfile() },
                devices: { () async throws(AccountError) -> [AccountDevice] in try await services.fetchDevices() }
            )
        }
    }

    static let freshness: TimeInterval = 60

    @Published private(set) var profile = AccountRemote<AccountProfile>()
    @Published private(set) var devices = AccountRemote<[AccountDevice]>()
    @Published private(set) var activity: Activity?
    @Published private(set) var signInFailure: String?
    @Published var actionFailure: AccountActionFailure?
    @Published var presentsDeviceLimit = false
    // The sign-in sheet: Use a Company Server… here, or a sign-in asked for anywhere else in the app.
    @Published var signInRequest: SignInRequest?
    @Published var presentsLicenseKey = false
    // Read once when the sheet opens, not on every render: it comes from the Keychain.
    @Published private(set) var licenseKeyPrefill: String?
    @Published var presentsOfflineImporter = false
    @Published var pendingRemoval: AccountSettingsContent.DeviceRow?

    let services: AccountServices
    // The key flows a row of an account with end-to-end keys is removed through, as End-to-End Encryption removes one.
    let deviceKeys: AccountKeysModel
    private let loader: Loader
    private let now: () -> Date
    private let openURL: @MainActor (URL) -> Void
    private let teamLibrary: @MainActor () -> TeamLibrary
    private let keys: AccountKeysSignOut
    private let askSignOut: @MainActor (AccountSignOutConfirmation) async -> AccountSignOutAnswer
    private let closeSignOutQuestion: @MainActor () -> Void
    private var asksSignOut = false
    private var stateObserver: AnyCancellable?
    private var keyRemovals: AnyCancellable?
    private var loadedSignedIn: Bool?
    // Bumped when the loaded data is dropped, so a load still out for the old account lands nowhere.
    private var generation = 0
    private var lastLoad: Date?
    private var returnsFromPortal = false

    init(
        services: AccountServices,
        deviceKeys: AccountKeysModel,
        loader: Loader? = nil,
        now: @escaping () -> Date = { Date() },
        openURL: @escaping @MainActor (URL) -> Void = { _ = WebPageOpener.open($0, scope: .httpsOrLoopbackHTTP) },
        teamLibrary: @escaping @MainActor () -> TeamLibrary = { .shared },
        keys: AccountKeysSignOut = .live,
        askSignOut: @escaping @MainActor (AccountSignOutConfirmation) async -> AccountSignOutAnswer = AccountSignOutPrompt.ask,
        closeSignOutQuestion: @escaping @MainActor () -> Void = AccountSignOutPrompt.close
    ) {
        self.services = services
        self.deviceKeys = deviceKeys
        self.loader = loader ?? .live(services)
        self.now = now
        self.openURL = openURL
        self.teamLibrary = teamLibrary
        self.keys = keys
        self.askSignOut = askSignOut
        self.closeSignOutQuestion = closeSignOutQuestion
        stateObserver = services.access.$state
            .dropFirst()
            .sink { [weak self] state in
                guard let self else { return }
                objectWillChange.send()
                // Signed out some other way while Sign Out asks: nothing is left to sign out of.
                if !state.isSignedIn, asksSignOut {
                    closeSignOutQuestion()
                }
                if let loadedSignedIn, state.isSignedIn != loadedSignedIn {
                    Task { await self.reload() }
                }
            }
        keyRemovals = deviceKeys.rowRemoved
            .sink { [weak self] _ in
                Task { await self?.loadDevices() }
            }
    }

    var access: FeatureAccess {
        services.access
    }

    var content: AccountSettingsContent {
        AccountSettingsContent.make(
            state: services.access.state,
            profile: profile.value,
            devices: devices.value,
            machineID: services.machineID,
            now: now()
        )
    }

    var isBusy: Bool {
        activity != nil
    }

    // Every show of the pane and every return to the window: a portal visit may have changed the account.
    func refreshOnVisit() async {
        guard returnsFromPortal else {
            await reloadIfStale()
            return
        }
        returnsFromPortal = false
        await services.checkNow()
        await reload()
    }

    func reloadIfStale() async {
        if services.access.state.isSignedIn == loadedSignedIn, let lastLoad,
           now().timeIntervalSince(lastLoad) < Self.freshness {
            return
        }
        await reload()
    }

    // Keeps what it loaded before when a load fails; a sign-in or sign-out drops it first.
    func reload() async {
        let isSignedIn = services.access.state.isSignedIn
        if isSignedIn != loadedSignedIn {
            forgetLoaded()
            loadedSignedIn = isSignedIn
        }
        guard isSignedIn else { return }
        let started = generation
        async let profileLoad = loadProfile()
        async let devicesLoad = loadDevices()
        let (profileLoaded, devicesLoaded) = await (profileLoad, devicesLoad)
        guard started == generation, profileLoaded, devicesLoaded else { return }
        lastLoad = now()
    }

    @discardableResult
    func loadProfile() async -> Bool {
        let started = generation
        profile.isLoading = true
        do throws(AccountError) {
            let value = try await loader.profile()
            guard started == generation else { return false }
            profile = AccountRemote(value: value)
            return true
        } catch .canceled {
            if started == generation {
                profile.isLoading = false
            }
            return false
        } catch {
            guard started == generation else { return false }
            profile.isLoading = false
            profile.failure = error.friendlyDescription ?? String(localized: "Could not load your teams.")
            return false
        }
    }

    @discardableResult
    func loadDevices() async -> Bool {
        let started = generation
        devices.isLoading = true
        do throws(AccountError) {
            let value = try await loader.devices()
            guard started == generation else { return false }
            devices = AccountRemote(value: value)
            return true
        } catch .canceled {
            if started == generation {
                devices.isLoading = false
            }
            return false
        } catch {
            guard started == generation else { return false }
            devices.isLoading = false
            devices.failure = error.friendlyDescription ?? String(localized: "Could not load your devices.")
            return false
        }
    }

    func signIn(using authenticator: some WebAuthenticating) async {
        signInFailure = nil
        activity = .signingIn
        defer { activity = nil }
        do throws(AccountError) {
            try await services.signIn(using: authenticator)
        } catch {
            signInFailure = error.friendlyDescription
            return
        }
        presentDeviceLimitIfReached()
    }

    // The account's own sign-in over this Mac's license key's (core ADR 0112). Closing the page says nothing.
    func renewSignIn(using authenticator: some WebAuthenticating) async {
        guard activity == nil else { return }
        signInFailure = nil
        activity = .signingIn
        defer { activity = nil }
        do throws(AccountError) {
            try await services.renewSignIn(using: authenticator)
        } catch {
            signInFailure = AccountSignInRenewal.failure(error)
        }
    }

    // The whole of Sign Out. What an upload leaves is asked about again; signed out another way meanwhile, the flow
    // ends and the data stays with its owner. Once signed out, the account's Team Library data is deleted, verified.
    func signOut() async {
        guard activity == nil else { return }
        activity = .signingOut
        defer { activity = nil }
        let teamLibrary = teamLibrary()
        // Everything below is this sign-in's: another one that began meanwhile is never signed out or deleted.
        let session = services.access.state.sessionID
        let isCurrent: @MainActor () -> Bool = { [services] in
            services.isSignedIn && services.access.state.sessionID == session
        }
        var changes = await teamLibrary.unsentChanges()
        // Lost as of the last pass: since then someone may have added the account again.
        if (try? changes.get())?.areAllLost == true {
            changes = await teamLibrary.upload().unsent
        }
        var failure: TeamLibraryFailure?
        let erasesKeys = await keys.holdsKeys()
        let liveTexts = await teamLibrary.unsentLiveTextCount()
        while isCurrent() {
            asksSignOut = true
            let listed = try? changes.get()
            let answer = await askSignOut(AccountSignOutConfirmation(
                teamChanges: listed?.names,
                uploadFailure: failure,
                removesOfflineFile: services.access.state.entitlement?.isOffline == true,
                erasesKeys: erasesKeys,
                listFailure: Self.failure(of: changes),
                changesAreLost: listed?.areAllLost ?? false,
                liveTexts: liveTexts
            ))
            asksSignOut = false
            guard isCurrent() else { return }
            switch answer {
            case .cancel:
                return
            case .discard:
                await finishSignOut(teamLibrary, session: session, isCurrent: isCurrent)
                return
            case .upload:
                (changes, failure) = await teamLibrary.upload()
                if (try? changes.get())?.names.isEmpty == true, liveTexts == 0, isCurrent() {
                    await finishSignOut(teamLibrary, session: session, isCurrent: isCurrent)
                    return
                }
            }
        }
    }

    private static func failure(of listed: Result<TeamLibraryUnsentEdits, TeamLibraryFailure>) -> TeamLibraryFailure? {
        guard case .failure(let failure) = listed else { return nil }
        return failure
    }

    private func finishSignOut(
        _ teamLibrary: TeamLibrary,
        session: String?,
        isCurrent: @escaping @MainActor () -> Bool
    ) async {
        // The key device is revoked while the sign-in it proves itself with still works (core ADR 0051, Sign Out).
        guard await keys.signOut(isCurrent) else { return }
        let deleted = await teamLibrary.signOut(session: session) { [services] in await services.signOut() }
        guard deleted == false else { return }
        actionFailure = AccountActionFailure(
            title: String(localized: "Team Library Data Is Still on This Mac"),
            message: String(localized: "TablePro couldn't delete the Team Library data of the account you signed out of. Team Library stays off until it can.")
        )
    }

    func checkNow() async {
        activity = .checking
        defer { activity = nil }
        await services.checkNow()
        await reload()
    }

    // The next return to the window checks the account again: billing, devices and teams change in the portal.
    func openPortal(_ url: URL) {
        returnsFromPortal = true
        openURL(url)
    }

    // A purchase lands on the account on the web too, so the return checks it as a portal visit does.
    func buy(_ purchase: LicensePurchaseOffer) {
        Telemetry.shared.upgradeClicked(from: purchase.referrer)
        openPortal(purchase.url)
    }

    // Remove… on a row: the key flows take a row of an account with end-to-end keys, else the account's own removal
    // asks to confirm.
    func requestRemoval(_ device: AccountSettingsContent.DeviceRow) async {
        guard await !deviceKeys.offerRemoval(row: device.id, name: device.name) else { return }
        pendingRemoval = device
    }

    func removeDevice(_ device: AccountSettingsContent.DeviceRow) async {
        pendingRemoval = nil
        activity = .removing(device.id)
        defer { activity = nil }
        do throws(AccountError) {
            try await services.removeDevice(device.id)
        } catch {
            actionFailure = error.deviceRemovalDescription(signedInWith: services.access.state.signInMethod).map {
                AccountActionFailure(
                    title: String(format: String(localized: "Couldn't Remove “%@”"), device.name),
                    message: $0
                )
            }
        }
        await loadDevices()
    }

    func importOfflineFile(at url: URL) async {
        activity = .importing
        defer { activity = nil }
        do throws(AccountError) {
            try await services.importOfflineFile(at: url)
        } catch {
            actionFailure = error.offlineFileDescription.map {
                AccountActionFailure(title: String(localized: "Couldn't Import the Offline File"), message: $0)
            }
        }
    }

    func offlineFilePickerFailed(_ error: any Error) {
        actionFailure = AccountActionFailure(
            title: String(localized: "Couldn't Import the Offline File"),
            message: error.localizedDescription
        )
    }

    // Nil when the key signed this Mac in or the exchange was canceled; the message to show beside the key otherwise.
    func useLicenseKey(_ key: String) async -> String? {
        activity = .usingKey
        defer { activity = nil }
        do throws(AccountError) {
            _ = try await services.useLicenseKey(key)
        } catch .canceled {
            return nil
        } catch {
            return error.licenseKeyDescription ?? String(localized: "Could not use this license key.")
        }
        presentsLicenseKey = false
        presentDeviceLimitIfReached()
        // The key may belong to another account than the one signed in before. The sheet closing cancels its own
        // task, so the reload runs outside it.
        forgetLoaded()
        Task { await reload() }
        return nil
    }

    func presentLicenseKey() {
        licenseKeyPrefill = services.storedLicenseKey
        presentsLicenseKey = true
    }

    // A Mac already signed in has nothing to sign in to, and one the pane is signing in waits for that browser page.
    func presentSignIn(entersCompanyServer: Bool = false) {
        guard !services.isSignedIn, !isBusy, signInRequest == nil else { return }
        signInRequest = SignInRequest(entersCompanyServer: entersCompanyServer)
    }

    // Signed out on a company server that a configuration profile does not lock: back to tablepro.app.
    func useTableProServer() async {
        guard activity == nil else { return }
        signInFailure = nil
        activity = .choosingServer
        defer { activity = nil }
        do throws(AccountError) {
            // Nil would fall back to a server a configuration profile sets as the default.
            try await services.chooseServer(AccountServer.production.apiOrigin)
        } catch {
            signInFailure = error.friendlyDescription
        }
    }

    func presentDeviceLimitIfReached() {
        if case .deviceLimitReached = services.access.state.refresh {
            presentsDeviceLimit = true
        }
    }

    private func forgetLoaded() {
        generation += 1
        lastLoad = nil
        profile = AccountRemote()
        devices = AccountRemote()
    }
}
