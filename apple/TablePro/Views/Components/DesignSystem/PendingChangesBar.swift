//
//  PendingChangesBar.swift
//  TablePro
//

import SwiftUI

struct PendingChangeSummary: Equatable {
    var added = 0
    var edited = 0
    var deleted = 0

    var total: Int { added + edited + deleted }

    // "3 unsaved changes: 2 edited, 1 deleted", with the parts left out that are zero.
    func text(locale: Locale = .current) -> String {
        let count = String(AttributedString(
            localized: "^[\(total) unsaved change](inflect: true)",
            locale: locale
        ).characters)
        guard parts.count > 1 else { return count }
        return String(
            format: String(localized: "%1$@: %2$@", comment: "A change count and its breakdown, as in 3 changes: 2 edited, 1 deleted"),
            count,
            breakdown(locale: locale)
        )
    }

    // "2 edited, 1 deleted"
    func breakdown(locale: Locale = .current) -> String {
        parts.formatted(.list(type: .and, width: .narrow).locale(locale))
    }

    private var parts: [String] {
        [
            added > 0 ? String.localizedStringWithFormat(String(localized: "%lld added"), added) : nil,
            edited > 0 ? String.localizedStringWithFormat(String(localized: "%lld edited"), edited) : nil,
            deleted > 0 ? String.localizedStringWithFormat(String(localized: "%lld deleted"), deleted) : nil
        ].compactMap { $0 }
    }
}

enum PendingChangesVerb: Equatable {
    case save
    case apply
    case create
    case createTable

    var title: String {
        switch self {
        case .save: String(localized: "Save")
        case .apply: String(localized: "Apply")
        case .create: String(localized: "Create")
        case .createTable: String(localized: "Create Table")
        }
    }
}

// The one commit surface: what is pending, then Review, Discard and the verb that commits it.
struct PendingChangesBar: View {
    let summary: PendingChangeSummary
    // Said instead of the change count, where what is pending is not a list of changes, such as a new table.
    var message: String?
    var verb: PendingChangesVerb = .save
    var isCommitting = false
    var canCommit = true
    var onReview: (() -> Void)?
    var onDiscard: (() -> Void)?
    // Only the grid's bar: the row edits there are what a beginner takes for already written.
    var explainsUnsavedEdits = false
    let onCommit: () -> Void

    var body: some View {
        let text = message ?? summary.text()
        HStack(spacing: 8) {
            Text(text)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let onReview {
                Button(String(localized: "Review"), action: onReview)
                    .accessibilityIdentifier("pending-changes-review")
            }
            if let onDiscard {
                Button(String(localized: "Discard"), role: .destructive, action: onDiscard)
                    .disabled(isCommitting)
                    .accessibilityIdentifier("pending-changes-discard")
            }
            // No key equivalent here: Command-S belongs to the menu command that commits the same changes.
            Button(verb.title, action: onCommit)
                .disabled(isCommitting || !canCommit || (message == nil && summary.total == 0))
                .accessibilityIdentifier("pending-changes-commit")
                .unsavedEditsTipAnchor(isEnabled: explainsUnsavedEdits)
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .paneBarBackground()
        .accessibilityElement(children: .contain)
        .accessibilityLabel(text)
    }
}
