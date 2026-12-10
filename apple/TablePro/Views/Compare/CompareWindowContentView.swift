//
//  CompareWindowContentView.swift
//  TablePro
//
//  The strip at the top of the detail column: whether anything has been written,
//  and the run in progress.
//

import SwiftUI

/// The one line that says whether anything has been written, plus in-flight progress.
///
/// It sits at the top rather than the bottom for the reason the HIG gives about bottom bars, and
/// it is deliberately not an action bar: it carries state and a Cancel, never a primary action.
internal struct CompareStatusStrip: View {
    @ObservedObject internal var session: CompareSyncSession

    internal var body: some View {
        HStack(spacing: 12) {
            Label {
                Text(session.bannerText)
            } icon: {
                Image(systemName: symbol)
            }
            .font(.callout)

            if let target = session.target {
                Divider().frame(height: 14)
                HStack(spacing: 6) {
                    ConnectionTile(
                        type: target.databaseType,
                        iconName: target.iconName,
                        identityColor: target.color.isDefault ? nil : target.color,
                        size: 16
                    )
                    Text(String(format: String(localized: "Target: %@"), target.qualifiedDescription))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            Spacer(minLength: 12)

            if session.isBusy {
                CompareProgressView(session: session)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
    }

    private var symbol: String {
        switch session.activity {
        case .applying: return "exclamationmark.triangle.fill"
        case .comparing, .connecting, .buildingScript: return "magnifyingglass"
        case .idle: return session.hasWrittenToTarget ? "checkmark.circle" : "eye"
        }
    }
}
