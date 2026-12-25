//
//  TransferResults+Backup.swift
//  TablePro
//

import SwiftUI

internal enum BackupJobKind {
    case backup
    case restore
}

internal enum BackupJobOutcome {
    case backupSuccess(database: String, destination: URL, bytes: Int64)
    case restoreSuccess(database: String, source: URL, skippedSettings: [String])
    // One failing database does not stop the rest, so the result reports each one.
    case batch(outcomes: [NativeDumpBatchOutcome], directory: URL)
    case failure(message: String, targetMayBeModified: Bool)
    case cancelled
}

extension TransferResults {
    internal static func backup(_ kind: BackupJobKind, _ outcome: BackupJobOutcome) -> TransferResult {
        let title = backupTitle(kind, outcome)
        switch outcome {
        case .backupSuccess, .restoreSuccess:
            return TransferResult(outcome: .succeeded, title: title, message: backupMessage(kind, outcome))
        case .batch(let outcomes, _):
            let succeeded = outcomes.filter(\.succeeded).count
            let verdict: TransferResult.Outcome = succeeded == outcomes.count && succeeded > 0
                ? .succeeded
                : (succeeded == 0 ? .failed : .succeededWithIssues)
            return TransferResult(outcome: verdict, title: title)
        case .failure(let report, let targetMayBeModified):
            return TransferResult(
                outcome: .failed,
                title: title,
                message: targetMayBeModified ? partialStateWarning : "",
                details: TransferResult.Details(shown: report, copied: report)
            )
        case .cancelled:
            return TransferResult(outcome: .stopped, title: title, message: backupMessage(kind, outcome))
        }
    }

    internal static func backupShowsFinder(_ outcome: BackupJobOutcome) -> Bool {
        switch outcome {
        case .backupSuccess: return true
        case .batch(let outcomes, _): return outcomes.contains(where: \.succeeded)
        case .restoreSuccess, .failure, .cancelled: return false
        }
    }

    nonisolated internal static func skippedSettingsNote(_ settings: [String]) -> String? {
        guard let first = settings.first else { return nil }
        guard settings.count > 1 else {
            return String(
                format: String(localized: "Skipped the %@ setting, which this server does not recognize."),
                first
            )
        }
        return String(
            format: String(localized: "Skipped settings this server does not recognize: %@."),
            settings.formatted(.list(type: .and))
        )
    }

    private static var partialStateWarning: String {
        String(localized: "The target database may be in a partial state. Review it and clean up as needed.")
    }

    private static func backupMessage(_ kind: BackupJobKind, _ outcome: BackupJobOutcome) -> String {
        let detail = backupDetail(kind, outcome)
        guard case .restoreSuccess(_, _, let skippedSettings) = outcome,
              let note = skippedSettingsNote(skippedSettings) else {
            return detail ?? ""
        }
        return [detail, note].compactMap { $0 }.joined(separator: "\n\n")
    }

    private static func backupTitle(_ kind: BackupJobKind, _ outcome: BackupJobOutcome) -> String {
        switch outcome {
        case .backupSuccess:
            return String(localized: "Backup Complete")
        case .restoreSuccess:
            return String(localized: "Restore Complete")
        case .failure:
            switch kind {
            case .backup: return String(localized: "Couldn't Back Up")
            case .restore: return String(localized: "Couldn't Restore")
            }
        case .cancelled:
            switch kind {
            case .backup: return String(localized: "Backup Cancelled")
            case .restore: return String(localized: "Restore Cancelled")
            }
        case .batch(let outcomes, _):
            guard !outcomes.isEmpty, outcomes.allSatisfy(\.succeeded) else {
                return String(localized: "Backup Finished With Problems")
            }
            return String(localized: "Backup Complete")
        }
    }

    private static func backupDetail(_ kind: BackupJobKind, _ outcome: BackupJobOutcome) -> String? {
        switch outcome {
        case .backupSuccess(let database, let destination, let bytes):
            let size = ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
            return String(
                format: String(localized: "Saved %@ of \u{201C}%@\u{201D} to %@"),
                size,
                database,
                destination.path
            )
        case .restoreSuccess(let database, let source, _):
            return String(
                format: String(localized: "Restored \u{201C}%@\u{201D} from %@"),
                database,
                source.path
            )
        case .cancelled:
            return kind == .restore ? partialStateWarning : nil
        case .failure, .batch:
            return nil
        }
    }
}

// The backup or restore result: the shared transfer result, with each database's row under it for a batch.
internal struct BackupTransferResultView: View {
    let kind: BackupJobKind
    let outcome: BackupJobOutcome
    let onClose: () -> Void
    let onShowInFinder: (() -> Void)?

    var body: some View {
        TransferResultView(TransferResults.backup(kind, outcome), onDone: onClose) {
            if case .batch(let outcomes, let directory) = outcome {
                BackupOutcomeList(outcomes: outcomes, directory: directory)
            }
        } actions: {
            if TransferResults.backupShowsFinder(outcome), let onShowInFinder {
                Button(String(localized: "Show in Finder")) {
                    onShowInFinder()
                    onClose()
                }
            }
        }
    }
}

// The folder is a labelled row and each database its own row: one text block read as a single path (#3046).
internal struct BackupOutcomeList: View {
    let outcomes: [NativeDumpBatchOutcome]
    let directory: URL

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            LabeledContent {
                Text(directory.path(percentEncoded: false))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
            } label: {
                Text("Destination")
            }
            .font(.callout)

            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(BackupOutcomeRow.rows(for: outcomes)) { row in
                        outcomeRow(row)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(8)
            }
            .frame(maxWidth: .infinity)
            .frame(maxHeight: 200)
            .background(Color(nsColor: .textBackgroundColor))
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .stroke(Color(nsColor: .separatorColor), lineWidth: 1)
            )
        }
    }

    private func outcomeRow(_ row: BackupOutcomeRow) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Image(systemName: Self.symbolName(for: row.state))
                    .foregroundStyle(Self.tint(for: row.state))
                    .accessibilityLabel(Self.stateAccessibilityLabel(for: row.state))
                Text(row.database)
                    .font(.callout)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                Spacer(minLength: 8)
                Text(Self.stateLabel(for: row))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if let errorDetail = row.errorDetail {
                RevealedTextView(errorDetail)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            } else if row.state == .succeeded {
                Text(row.fileName)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
            }
        }
    }

    private static func symbolName(for state: BackupOutcomeRow.State) -> String {
        switch state {
        case .succeeded: return "checkmark.circle.fill"
        case .failed: return "xmark.circle.fill"
        case .cancelled: return "slash.circle"
        }
    }

    private static func tint(for state: BackupOutcomeRow.State) -> Color {
        switch state {
        case .succeeded: return NoticeSeverity.success.tint
        case .failed: return NoticeSeverity.error.tint
        case .cancelled: return .secondary
        }
    }

    // A successful row's trailing text is its size, so without this VoiceOver hears the state only as a color.
    private static func stateAccessibilityLabel(for state: BackupOutcomeRow.State) -> String {
        switch state {
        case .succeeded: return String(localized: "Backed up")
        case .failed: return String(localized: "Failed")
        case .cancelled: return String(localized: "Cancelled")
        }
    }

    internal static func stateLabel(for row: BackupOutcomeRow) -> String {
        switch row.state {
        case .succeeded: return row.size ?? ""
        case .failed: return String(localized: "Failed")
        case .cancelled: return String(localized: "Cancelled")
        }
    }
}
