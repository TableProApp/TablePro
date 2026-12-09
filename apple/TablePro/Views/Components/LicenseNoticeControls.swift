import AppKit
import SwiftUI
import TableProFFI
import TableProHTTP

struct LicenseNoticeActionButton: View {
    let action: LicenseNoticeAction
    let referrer: SupportReferrerArg

    @ObservedObject private var featureAccess = FeatureAccess.shared
    // Local: AccountServices runs one check at a time, and this button only needs to know its own is out.
    @State private var isChecking = false

    var body: some View {
        switch action {
        case .signIn:
            Button(action.title) { WindowOpener.shared.openAccountSignIn() }
        case .renewSignIn:
            AccountSignInRenewalButton()
        case .purchase:
            if let offer = action.purchaseOffer(from: referrer, state: featureAccess.state) {
                LicensePurchaseLink(offer: offer)
            }
        case .openAccountSettings(let page):
            Button(action.title) {
                WindowOpener.shared.openSettings(page.map { SettingsLocation(page: $0) } ?? .root(.account))
            }
        case .retryValidation:
            HStack(spacing: 6) {
                Button(action.title) {
                    isChecking = true
                    Task {
                        await AccountServices.shared.checkNow()
                        isChecking = false
                    }
                }
                .disabled(isChecking)

                if isChecking {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel(Text("Checking…"))
                }
            }
        }
    }
}

struct LicensePurchaseLink: View {
    let offer: LicensePurchaseOffer

    var body: some View {
        Link(offer.title, destination: offer.url)
            .countsUpgradeClicks(from: offer.referrer)
            .accessibilityHint(Text(offer.hint))
    }
}

// Sign In… over a license key's sign-in, with its progress beside it; a failure says why in an alert, since a gate has
// no room for it.
struct AccountSignInRenewalButton: View {
    @State private var isRenewing = false

    var body: some View {
        HStack(spacing: 6) {
            if isRenewing {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Signing in"))
            }

            Button(LicenseNoticeAction.renewSignIn.title) {
                isRenewing = true
                Task {
                    await AccountSignInRenewal.run()
                    isRenewing = false
                }
            }
            .disabled(isRenewing)
            .accessibilityIdentifier("license-renew-sign-in")
        }
    }
}

// The account's own sign-in over a license key's, for a surface that opens no Settings: the sign-in page over the
// window in front, as Sign In's opens.
@MainActor
internal enum AccountSignInRenewal {
    // True once the sign-in is the account's own. Closing the page says nothing; any other failure says why.
    @discardableResult
    static func run(services: AccountServices = .shared) async -> Bool {
        do throws(AccountError) {
            try await services.renewSignIn(using: WebAuthenticationSessionAuthenticator { NSApp.keyWindow ?? NSApp.mainWindow })
            return true
        } catch {
            guard let message = failure(error) else { return false }
            let alert = NSAlert()
            alert.alertStyle = .warning
            alert.messageText = String(localized: "Couldn't sign in")
            alert.informativeText = message
            AlertHelper.present(alert, in: NSApp.keyWindow) { _ in }
            return false
        }
    }

    // Nil for the person closing the page or declining in the browser.
    nonisolated static func failure(_ error: AccountError) -> String? {
        switch error {
        case .canceled, .oauth("access_denied", _):
            return nil
        // The core revoked the other account's tokens and kept this sign-in.
        case .server(_, "step_up_other_account"):
            return String(
                localized: "The browser signed in to a different account. Sign in with the account this Mac uses, or sign out first to switch accounts."
            )
        default:
            return error.friendlyDescription ?? String(localized: "Could not sign in. Try again.")
        }
    }
}

// Kept on screen while a new check runs, so a repeat failure reads as the spinner coming and going.
struct LicenseCheckFailureLine: View {
    @ObservedObject private var featureAccess = FeatureAccess.shared

    var body: some View {
        if let failure = LicensePresentation.checkFailureMessage(featureAccess.state.refresh) {
            NoticeLabel(failure, severity: .warning)
                .font(.subheadline)
        }
    }
}

struct LicenseGateRow: View {
    let feature: ProFeature

    @ObservedObject private var featureAccess = FeatureAccess.shared

    var body: some View {
        if let notice = LicensePresentation.gate(for: feature, state: featureAccess.state) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(notice.title)

                    Text(notice.message)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)

                    if notice.action == .retryValidation {
                        LicenseCheckFailureLine()
                            .padding(.top, 2)
                    }
                }

                Spacer(minLength: 0)

                if let alternative = notice.alternative {
                    LicenseNoticeActionButton(action: alternative, referrer: .gate(feature: feature.rawValue))
                }

                if let action = notice.action {
                    LicenseNoticeActionButton(action: action, referrer: .gate(feature: feature.rawValue))
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("license-gate-\(feature.rawValue)")
            .onAppear { Telemetry.shared.featureGateShown(feature, access: featureAccess.check(feature)) }
        }
    }
}

extension LicenseNoticeAction {
    // For a surface with no room for the outcome: Settings > Account shows how a check went.
    @MainActor
    func perform(referrer: SupportReferrerArg) {
        switch self {
        case .signIn:
            WindowOpener.shared.openAccountSignIn()
        case .renewSignIn:
            Task { await AccountSignInRenewal.run() }
        case .purchase:
            guard let offer = purchaseOffer(from: referrer, state: FeatureAccess.shared.state) else { return }
            Telemetry.shared.upgradeClicked(from: offer.referrer)
            WebPageOpener.open(offer.url, scope: .https)
        case .openAccountSettings(let page):
            WindowOpener.shared.openSettings(page.map { SettingsLocation(page: $0) } ?? .root(.account))
        case .retryValidation:
            WindowOpener.shared.openSettings(tab: .account)
            Task { await AccountServices.shared.checkNow() }
        }
    }
}

@MainActor
internal enum LicenseGateAlert {
    // A sheet, never runModal: a UI test without a plan froze the app on it. `afterSignIn` runs once a Sign In… the
    // alert offered made the sign-in the account's own, so the person goes on with what they asked for.
    static func present(
        for feature: ProFeature,
        in window: NSWindow?,
        access: FeatureAccess = .shared,
        afterSignIn: (@MainActor () -> Void)? = nil
    ) {
        guard let notice = LicensePresentation.gate(for: feature, state: access.state) else { return }
        Telemetry.shared.featureGateShown(feature, access: access.check(feature))
        let actions = Self.actions(for: notice)
        AlertHelper.present(makeAlert(for: notice), in: window) { response in
            let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
            guard actions.indices.contains(index) else { return }
            guard actions[index] == .renewSignIn, let afterSignIn else {
                actions[index].perform(referrer: .gate(feature: feature.rawValue))
                return
            }
            Task {
                if await AccountSignInRenewal.run() {
                    afterSignIn()
                }
            }
        }
    }

    static func actions(for notice: LicenseNotice) -> [LicenseNoticeAction] {
        [notice.action, notice.alternative].compactMap { $0 }
    }

    // A notice with no way out, such as a feature a company's license leaves out, still says why: the Account pane
    // never explains it, so opening it instead left the person with no reason.
    static func makeAlert(for notice: LicenseNotice) -> NSAlert {
        let alert = NSAlert()
        alert.alertStyle = .informational
        alert.messageText = notice.title
        alert.informativeText = notice.message
        let actions = Self.actions(for: notice)
        guard !actions.isEmpty else {
            alert.addButton(withTitle: String(localized: "OK"))
            return alert
        }
        for action in actions {
            alert.addButton(withTitle: action.title)
        }
        AlertHelper.addCancelButton(to: alert, title: String(localized: "Cancel"))
        return alert
    }
}
