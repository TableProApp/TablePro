//
//  SetupGuideAccountSteps.swift
//  TablePro
//

import SwiftUI

// Optional: Continue and Skip both leave the account as it is, and the sign-in window stays reachable from Settings.
internal struct SetupGuideSignInStep: View {
    @ObservedObject var model: SetupGuideModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Button {
                model.signIn()
            } label: {
                Label(String(localized: "Sign In…"), systemImage: "person.crop.circle")
            }
            .secondaryActionStyle()
            .heroControlSize()
            .accessibilityIdentifier("setup-guide-sign-in")

            Text(String(localized: "You can sign in later in Settings > Account."))
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// Opens on the setting in force, so the page never shows sharing as off while it is on.
internal struct SetupGuideUsageDataStep: View {
    @ObservedObject var model: SetupGuideModel

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(spacing: 8) {
                choice(
                    shares: true,
                    title: String(localized: "Share Usage Data"),
                    detail: String(localized: "Sends the details listed below."),
                    symbol: "chart.bar.xaxis"
                )
                choice(
                    shares: false,
                    title: String(localized: "Don't Share"),
                    detail: String(localized: "Sends no usage events."),
                    symbol: "hand.raised"
                )
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "Share Usage Data?"))

            Text(
                """
                Sent to PostHog: app and macOS versions, Mac model, screen size, architecture, language, \
                time zone, database types, connection count, first connection and query, plan prompts, \
                sign-in and sign-out, and your account ID once you sign in. Never hostnames, credentials, \
                queries, or rows.
                """
            )
            .font(.callout)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func choice(shares: Bool, title: String, detail: String, symbol: String) -> some View {
        SetupGuideChoiceTile(
            symbol: symbol,
            title: title,
            detail: detail,
            isSelected: model.sharesUsageData == shares,
            select: { model.sharesUsageData = shares }
        )
        .accessibilityAddTraits(model.sharesUsageData == shares ? .isSelected : [])
        .accessibilityIdentifier(shares ? "setup-guide-share-usage" : "setup-guide-dont-share-usage")
    }
}
