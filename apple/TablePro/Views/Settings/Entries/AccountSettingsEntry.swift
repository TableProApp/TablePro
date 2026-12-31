import SwiftUI
import UniformTypeIdentifiers

internal struct AccountSettingsEntry: View {
    internal let context: SettingsPaneContext

    internal var body: some View {
        AccountSettingsView(model: context.models.account) { [context] in
            context.navigation.push(.page(.accountDevices), in: .account)
        }
    }
}

internal struct AccountSettingsPageEntry: View {
    internal let route: SettingsRoute
    internal let context: SettingsPaneContext

    internal var body: some View {
        switch route {
        case .page(.accountFeatures):
            AccountFeaturesPage(access: context.models.account.access)
        case .page(.accountDevices):
            AccountDevicesPage(model: context.models.account)
        case .page(.accountTeams):
            AccountTeamsPage(model: context.models.account)
        case .page(.accountEncryption):
            AccountKeysPage(model: context.models.accountKeys)
        case .page(.accountOffline):
            AccountOfflinePage(model: context.models.account)
        case .team(let id, let name):
            teamKeysPage(id: id, name: name)
        case .vault(let id, _, let team):
            VaultPage(vaultID: id, team: team) { [context, route] in
                context.navigation.removeRoute(route)
            }
            .id(id)
        default:
            EmptyView()
        }
    }

    private func teamKeysPage(id: String, name: String) -> some View {
        let account = context.models.account
        let membership = account.profile.value?.memberships.first { $0.teamID == id }
        let team = membership.map(TeamKeysTeam.init) ?? TeamKeysTeam(id: id, name: name, role: nil)
        return TeamKeysPage(team: team, manage: account.services.portal.portalTeam(id)) { url in
            account.openPortal(url)
        }
        .id(id)
    }
}

// The root and every page share the model's sheets, dialogs and file panel, so they hang off the pane's stack.
internal struct AccountStackPresentations: ViewModifier {
    internal let context: SettingsPaneContext

    internal func body(content: Content) -> some View {
        content.modifier(AccountPresentations(model: context.models.account, visit: context.visit, context: context))
    }
}

private struct AccountPresentations: ViewModifier {
    private static let offlineFileTypes = [UTType(filenameExtension: "jwt") ?? .data]
    private static let signedInPages: [SettingsRoute] = [
        .page(.accountDevices), .page(.accountTeams), .page(.accountEncryption),
    ]

    @ObservedObject var model: AccountSettingsModel
    @ObservedObject var visit: SettingsPaneVisit
    @ObservedObject private var newVaults = NewVaultRequests.shared
    let context: SettingsPaneContext

    func body(content: Content) -> some View {
        content
            .task(id: visit.count) {
                await model.refreshOnVisit()
            }
            .onChange(of: model.access.state.isSignedIn) { isSignedIn in
                guard !isSignedIn else { return }
                for route in context.path.routes where Self.needsSignIn(route) {
                    context.navigation.removeRoute(route)
                }
            }
            .sheet(item: $model.signInRequest) { request in
                SignInSheet(services: model.services, entersCompanyServer: request.entersCompanyServer)
            }
            .background {
                Color.clear
                    .sheet(item: $newVaults.request) { request in
                        NewVaultSheet(model: NewVaultModel(teams: request.teams, teamID: request.teamID)) { [context] id, name, team in
                            context.navigation.open(
                                VaultSettings.location(vault: id, name: name, team: team),
                                recordsHistory: true
                            )
                        }
                    }
            }
            .sheet(isPresented: $model.presentsDeviceLimit) {
                DeviceLimitView(model: DeviceLimitModel(services: model.services, keys: AccountKeysModel(environment: .live)))
            }
            .sheet(isPresented: $model.presentsLicenseKey) {
                LicenseKeySheet(
                    storedKey: model.licenseKeyPrefill,
                    isWorking: model.activity == .usingKey
                ) { key in
                    await model.useLicenseKey(key)
                }
            }
            .fileImporter(
                isPresented: $model.presentsOfflineImporter,
                allowedContentTypes: Self.offlineFileTypes,
                allowsMultipleSelection: false
            ) { result in
                switch result {
                case .success(let urls):
                    if let url = urls.first {
                        Task { await model.importOfflineFile(at: url) }
                    }
                case .failure(let error):
                    model.offlineFilePickerFailed(error)
                }
            }
            .errorAlert($model.actionFailure) { $0.presentation }
            .messageAlert($model.pendingRemoval) { [model] device in
                .command(
                    String(format: String(localized: "Remove “%@”?"), device.name),
                    message: String(
                        localized: """
                            TablePro on that device signs out the next time it checks your account. Its paid features keep \
                            working until its last check expires.
                            """
                    ),
                    verb: String(localized: "Remove")
                ) {
                    Task { await model.removeDevice(device) }
                }
            }
    }

    private static func needsSignIn(_ route: SettingsRoute) -> Bool {
        switch route {
        case .team, .vault: true
        default: signedInPages.contains(route)
        }
    }
}
