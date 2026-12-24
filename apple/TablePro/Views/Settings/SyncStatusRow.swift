//
//  SyncStatusRow.swift
//  TablePro
//

import SwiftUI

// The Sync pane's Status row, for iCloud and for TablePro Sync alike. Review opens the changes waiting for approval,
// Resolve the Team Library conflicts.
struct SyncStatusRow<Accessory: View>: View {
    let title: String
    let symbolName: String
    let isWarning: Bool
    let isBusy: Bool
    let detail: String?
    var review: (() -> Void)?
    var resolve: (() -> Void)?
    // Spares the row an empty line under the status when the accessory draws nothing.
    var hasAccessory = false
    @ViewBuilder var accessory: () -> Accessory

    var body: some View {
        LabeledContent {
            // Review goes under the status, so the count never truncates in the pane's width.
            VStack(alignment: .trailing, spacing: 6) {
                // First baseline keeps the value on the label's baseline while the spinner shows.
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    if isBusy {
                        ProgressView()
                            .controlSize(.small)
                            .accessibilityHidden(true)
                    } else {
                        Image(systemName: symbolName)
                            .foregroundStyle(isWarning ? NoticeSeverity.warning.tint : NoticeSeverity.info.tint)
                            .accessibilityHidden(true)
                    }

                    // A grouped form keeps the accessibility value a text was first given, so each title is a text of its own.
                    Text(title)
                        .id(title)
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("settings-sync-status")
                }

                if review != nil || resolve != nil || hasAccessory {
                    HStack(spacing: 8) {
                        accessory()
                        if let review {
                            Button(String(localized: "Review…"), action: review)
                                .accessibilityHint(Text("Shows the Team Library changes that wait for your approval"))
                                .accessibilityIdentifier("settings-sync-review-approvals")
                        }
                        if let resolve {
                            Button(String(localized: "Resolve…"), action: resolve)
                                .accessibilityHint(Text("Shows the Team Library items you and a teammate both changed"))
                                .accessibilityIdentifier("settings-sync-resolve-conflicts")
                        }
                    }
                }
            }
        } label: {
            Text("Status")
            if let detail {
                Text(detail)
            }
        }
    }
}

extension SyncStatusRow where Accessory == EmptyView {
    init(
        title: String,
        symbolName: String,
        isWarning: Bool,
        isBusy: Bool,
        detail: String?,
        review: (() -> Void)? = nil,
        resolve: (() -> Void)? = nil
    ) {
        self.init(
            title: title,
            symbolName: symbolName,
            isWarning: isWarning,
            isBusy: isBusy,
            detail: detail,
            review: review,
            resolve: resolve,
            accessory: { EmptyView() }
        )
    }
}
