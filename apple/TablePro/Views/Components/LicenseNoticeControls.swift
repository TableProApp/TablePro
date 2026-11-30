import AppKit
import SwiftUI
import TableProFFI
import TableProHTTP

struct LicenseNoticeActionButton: View {
    let action: LicenseNoticeAction
    let referrer: SupportReferrerArg

    // Local: AccountServices runs one check at a time, and this button only needs to know its own is out.
    @State private var isChecking = false

    var body: some View {
        switch action {
        case .signIn:
            Button(action.title) { SignInWindowController.present() }
        case .purchase, .upgrade:
            Link(action.title, destination: SupportLinks.pricing(referrer))
                .countsUpgradeClicks(from: referrer)
        case .openAccountSettings(let page):
            Button(action.title) {
                WindowOpener.shared.openSettings(page.map(SettingsLocation.init(page:)) ?? .root(.account))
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
            SignInWindowController.present()
        case .purchase, .upgrade:
            Telemetry.shared.upgradeClicked(from: referrer)
            WebPageOpener.open(SupportLinks.pricing(referrer), scope: .https)
        case .openAccountSettings(let page):
            WindowOpener.shared.openSettings(page.map(SettingsLocation.init(page:)) ?? .root(.account))
        case .retryValidation:
            WindowOpener.shared.openSettings(tab: .account)
            Task { await AccountServices.shared.checkNow() }
        }
    }
}

@MainActor
internal enum LicenseGateAlert {
    // A sheet, never runModal: a UI test without a plan froze the app on it.
    static func present(for feature: ProFeature, in window: NSWindow?, access: FeatureAccess = .shared) {
        guard let notice = LicensePresentation.gate(for: feature, state: access.state) else { return }
        Telemetry.shared.featureGateShown(feature, access: access.check(feature))
        let actions = Self.actions(for: notice)
        AlertHelper.present(makeAlert(for: notice), in: window) { response in
            let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
            guard actions.indices.contains(index) else { return }
            actions[index].perform(referrer: .gate(feature: feature.rawValue))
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
