//
//  SupportView.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProFFI

// How TablePro is paid for and the two ways to pay, opened from the TablePro menu, the toolbar or the Welcome link.
struct SupportView: View {
    // The entry that opened the window, which its purchase and sponsor links report.
    let referrer: SupportReferrerArg

    @ObservedObject private var featureAccess = FeatureAccess.shared

    var body: some View {
        VStack(spacing: 20) {
            appIcon

            VStack(spacing: 12) {
                ForEach(paragraphs, id: \.self) { paragraph in
                    Text(paragraph)
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .foregroundStyle(.secondary)

            actions
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 28)
        .frame(width: 460)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var appIcon: some View {
        Image(nsImage: NSApp.applicationIconImage)
            .resizable()
            .scaledToFit()
            .frame(width: 64, height: 64)
            .accessibilityHidden(true)
    }

    private var paragraphs: [String] {
        switch featureAccess.supportAudience {
        case .supporter:
            return [
                String(localized: "Thanks. Your license is what pays for the next release."),
                String(
                    localized: """
                    TablePro takes no funding and sells no data. If you want to do more, \
                    sponsorship goes to the same place.
                    """
                )
            ]
        case .prospect:
            return [
                String(
                    localized: """
                    TablePro takes no funding, sells no data, and has no investors to answer to. \
                    Licenses are the whole business model.
                    """
                ),
                String(
                    localized: """
                    The app stays free, all of it, at work too. If TablePro saves you time, please \
                    buy a license. It is a request, not a condition, and it pays for the next \
                    release.
                    """
                )
            ]
        }
    }

    @ViewBuilder
    private var actions: some View {
        HStack(spacing: 12) {
            if let offer = Self.purchaseOffer(referrer: referrer, state: featureAccess.state) {
                LicensePurchaseLink(offer: offer)
                    .buttonStyle(.borderedProminent)
                    .accessibilityIdentifier("support-buy-license")
            }

            Link("Sponsor on GitHub", destination: SupportLinks.sponsors(referrer))
                .buttonStyle(.bordered)
                .accessibilityIdentifier("support-sponsor")
        }
        .controlSize(.large)
    }

    nonisolated static func purchaseOffer(referrer: SupportReferrerArg, state: AccountState) -> LicensePurchaseOffer? {
        guard FeatureAccess.resolveSupportAudience(state: state) == .prospect else { return nil }
        return LicensePurchase.offer(referrer, state: state)
    }
}

#Preview {
    SupportView(referrer: .support)
}
