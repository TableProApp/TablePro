//
//  View+UpgradeClicks.swift
//  TablePro
//

import SwiftUI
import TableProFFI

extension View {
    // A Link has no action of its own; its click reaches the openURL action before the browser opens.
    func countsUpgradeClicks(from referrer: SupportReferrerArg) -> some View {
        environment(\.openURL, OpenURLAction { url in
            Telemetry.shared.upgradeClicked(from: referrer)
            return .systemAction(url)
        })
    }
}
