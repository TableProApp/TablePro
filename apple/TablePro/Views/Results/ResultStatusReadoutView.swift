//
//  ResultStatusReadoutView.swift
//  TablePro
//

import SwiftUI

struct ResultStatusReadoutView: View {
    let readout: ResultStatusReadout
    // Off while the execution indicator owns the bar's one spinner.
    var showsLoadingIndicator = true

    var body: some View {
        Group {
            if let text = readout.text() {
                Text(verbatim: text)
            } else if showsLoadingIndicator {
                LoadingReveal(isActive: true) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel(String(localized: "Loading…"))
                }
            }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
        .monospacedDigit()
        .lineLimit(1)
        .truncationMode(.tail)
        .accessibilityIdentifier("result-status-readout")
    }
}

// Each offer says why the count is open, then the command that settles it.
struct ResultReadoutPopover: View {
    let offers: [ResultReadoutOffer]
    let perform: (ResultReadoutAction) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(offers) { offer in
                VStack(alignment: .leading, spacing: 6) {
                    Text(offer.note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Button(offer.action.title) {
                        perform(offer.action)
                    }
                    .accessibilityIdentifier(offer.action.identifier)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: 260, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("result-readout-popover")
    }
}
