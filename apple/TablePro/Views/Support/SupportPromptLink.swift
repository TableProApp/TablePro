//
//  SupportPromptLink.swift
//  TablePro
//

import SwiftUI
import TableProFFI

/// A standing link to the support screen, shown only to someone who has not bought a license.
///
/// It never interrupts, never counts anything down, and cannot be dismissed, because there is
/// nothing to dismiss: it is a line of text that opens a window when clicked. It disappears on
/// its own the moment a license is active.
struct SupportPromptLink: View {
    // Where the link sits, which the window's purchase link reports, so a sale says which link it came from.
    let referrer: SupportReferrerArg

    @ObservedObject private var featureAccess = FeatureAccess.shared

    @ViewBuilder
    var body: some View {
        if featureAccess.supportAudience == .prospect {
            Button {
                SupportWindowController.present(from: referrer)
            } label: {
                Text("Support TablePro")
            }
            .buttonStyle(.link)
            .accessibilityIdentifier("support-prompt-link")
        }
    }
}

#Preview {
    SupportPromptLink(referrer: .sidebar)
        .padding()
}
