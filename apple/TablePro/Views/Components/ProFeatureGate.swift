//
//  ProFeatureGate.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// A feature the plan does not include is the pane's unavailable state (SV-4): the system unavailable view in place of
// the content, never a blur over it.
struct ProFeatureGateModifier: ViewModifier {
    let feature: ProFeature

    @ObservedObject private var featureAccess = FeatureAccess.shared

    func body(content: Content) -> some View {
        if let notice = LicensePresentation.gate(for: feature, state: featureAccess.state) {
            unavailable(notice)
        } else {
            content
        }
    }

    private func unavailable(_ notice: LicenseNotice) -> some View {
        StatePaneLayout {
            Label(notice.title, systemImage: feature.systemImage)
        } description: {
            VStack(spacing: 6) {
                Text(notice.message)
                if notice.action == .retryValidation {
                    LicenseCheckFailureLine()
                }
            }
        } actions: {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) { actionButtons(notice) }
                VStack(spacing: 8) { actionButtons(notice) }
            }
            .heroControlSize()
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pro-feature-gate-\(feature.rawValue)")
        .onAppear { Telemetry.shared.featureGateShown(feature, access: featureAccess.check(feature)) }
    }

    @ViewBuilder
    private func actionButtons(_ notice: LicenseNotice) -> some View {
        if let alternative = notice.alternative {
            LicenseNoticeActionButton(action: alternative, referrer: .gate(feature: feature.rawValue))
                .secondaryActionStyle()
        }
        if let action = notice.action {
            LicenseNoticeActionButton(action: action, referrer: .gate(feature: feature.rawValue))
                .primaryActionStyle()
        }
    }
}

extension View {
    func requiresPro(_ feature: ProFeature) -> some View {
        modifier(ProFeatureGateModifier(feature: feature))
    }
}
