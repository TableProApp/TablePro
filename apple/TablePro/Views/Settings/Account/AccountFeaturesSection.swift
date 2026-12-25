import SwiftUI
import TableProFFI

internal struct AccountFeaturesPage: View {
    @ObservedObject var access: FeatureAccess

    nonisolated static func purchaseOffer(state: AccountState) -> LicensePurchaseOffer? {
        guard state.server.isProduction, !state.isSignedIn, state.entitlement == nil else { return nil }
        return LicensePurchase.offer(.settings, state: state)
    }

    var body: some View {
        Form {
            Section {
                ForEach(ProFeature.allCases, id: \.self) { feature in
                    AccountFeatureRow(feature: feature, gate: LicensePresentation.gate(for: feature, state: access.state))
                }
            } footer: {
                FormFooter {
                    if let footnote = LicensePresentation.featuresFootnote(state: access.state) {
                        Text(footnote)
                    }
                }
            }

            Section {
                if let offer = Self.purchaseOffer(state: access.state) {
                    LabeledContent {
                        LicensePurchaseLink(offer: offer)
                            .buttonStyle(.bordered)
                            .fixedSize()
                            .accessibilityIdentifier("account-buy-license")
                    } label: {
                        Text("Paid plans")
                        Text("Compare what each plan includes.")
                    }
                }

                LabeledContent {
                    Link(String(localized: "Learn More…"), destination: SupportLinks.licensingGuide)
                        .buttonStyle(.bordered)
                        .fixedSize()
                        .accessibilityIdentifier("account-licensing-guide")
                } label: {
                    Text("Plans and devices")
                    Text("How plans, devices and offline files work.")
                }
            }
        }
        .formStyle(.grouped)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SettingsPage.accountFeatures.pageIdentifier)
    }
}

private struct AccountFeatureRow: View {
    let feature: ProFeature
    // nil when the feature is included; otherwise what its gate says, so a company's license never reads as a plan to buy.
    let gate: LicenseNotice?

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: feature.systemImage)
                .foregroundStyle(.secondary)
                .frame(width: 20)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                Text(feature.displayName)

                Text(feature.featureDescription)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Spacer(minLength: 12)

            if let gate {
                Label {
                    Text("Not included")
                } icon: {
                    Image(systemName: "lock.fill")
                }
                .foregroundStyle(.secondary)
                .fixedSize()
                .help(gate.title)
                .accessibilityLabel(Text(gate.title))
            } else {
                Label {
                    Text("Included")
                        .foregroundStyle(.secondary)
                } icon: {
                    Image(systemName: NoticeSeverity.success.symbolName)
                        .foregroundStyle(NoticeSeverity.success.tint)
                }
                .fixedSize()
            }
        }
        .accessibilityElement(children: .combine)
    }
}
