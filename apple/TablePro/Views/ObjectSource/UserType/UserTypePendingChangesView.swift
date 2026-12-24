//
//  UserTypePendingChangesView.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

/// The queue, in the order it runs, with the server's answer on the change it refused.
struct UserTypePendingChangesView: View {
    @ObservedObject var model: UserTypeEditorModel
    let canSave: Bool
    let onPreviewSQL: () -> Void
    let onSave: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            if !model.changes.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(model.changes) { change in
                            row(change)
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 160)
                .fixedSize(horizontal: false, vertical: true)
                Divider()
            }
            bar
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("user-type-pending-changes")
    }

    private func row(_ change: StagedTypeChange) -> some View {
        let message = model.message(for: change)
        return HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: message == nil ? Self.symbolName(for: change.change) : NoticeSeverity.error.symbolName)
                .foregroundStyle(message == nil ? Color.secondary : NoticeSeverity.error.tint)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(change.summary)
                    .lineLimit(2)
                    .textSelection(.enabled)
                if let message {
                    Text(message)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
            Spacer(minLength: 8)
            Button {
                model.remove(change.id)
            } label: {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(.secondary)
                    .iconControlArea()
            }
            .buttonStyle(.borderless)
            .disabled(model.isSaving)
            .help(String(localized: "Remove this change from the queue"))
            .accessibilityLabel(String(format: String(localized: "Remove “%@”"), change.summary))
        }
        .font(.subheadline)
    }

    private static func symbolName(for change: PluginUserDefinedTypeChange) -> String {
        switch change {
        case .addEnumLabel, .addCheck, .addField:
            return "plus.circle"
        case .dropConstraint, .dropField:
            return "minus.circle"
        case .validateConstraint:
            return "checkmark.circle"
        default:
            return "pencil.circle"
        }
    }

    // The shared bar every staged edit commits through (SC-16); a partial save says what stopped it instead of the count.
    private var bar: some View {
        PendingChangesBar(
            summary: Self.summary(of: model.changes),
            message: model.saveSummary,
            isCommitting: model.isSaving,
            canCommit: canSave && model.hasChanges,
            onReview: model.hasChanges ? onPreviewSQL : nil,
            onDiscard: model.hasChanges ? { model.discardChanges() } : nil,
            onCommit: onSave
        )
    }

    static func summary(of changes: [StagedTypeChange]) -> PendingChangeSummary {
        changes.reduce(into: PendingChangeSummary()) { summary, staged in
            switch staged.change {
            case .addEnumLabel, .addCheck, .addField:
                summary.added += 1
            case .dropConstraint, .dropField:
                summary.deleted += 1
            default:
                summary.edited += 1
            }
        }
    }
}
