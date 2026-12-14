//
//  SupportPromptLink.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// A standing line for someone without a license: it never interrupts, and it goes once a license is active.
internal struct SupportPromptLink: View {
    // Where the link sits, which the window's purchase link reports, so a sale says which link it came from.
    let referrer: SupportReferrerArg

    @ObservedObject private var featureAccess = FeatureAccess.shared

    var body: some View {
        if featureAccess.showsSupportPrompt {
            Button(String(localized: "Support TablePro")) {
                SupportWindowController.present(from: referrer)
            }
            .buttonStyle(.link)
            .accessibilityIdentifier("support-prompt-link")
        }
    }
}
