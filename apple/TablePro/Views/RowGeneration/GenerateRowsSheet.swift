//
//  GenerateRowsSheet.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProUIModels

internal struct GenerateRowsSheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject internal var session: RowGenerationSession
    @State private var scriptError: ErrorPresentation?

    internal init(session: RowGenerationSession) {
        self.session = session
    }

    internal var body: some View {
        DialogScaffold(
            String(localized: "Generate Rows"),
            lead: String(format: String(localized: "%1$@ in %2$@"), session.tableName, session.scopeDescription)
        ) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } auxiliary: {
            leadingFooter
        } actions: {
            actionButtons
        }
        .fittedSheet(minWidth: 760, idealWidth: 820, minHeight: 480, idealHeight: 640)
        .interactiveDismissDisabled(session.phase == .running)
        .task { await session.loadIfNeeded() }
        .errorAlert($scriptError)
    }

    @ViewBuilder
    private var content: some View {
        switch session.phase {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Reading the table…"))))
        case .loadFailed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Table"),
                message: message
            )))
        case .configuring:
            GenerateRowsConfigureView(session: session)
        case .running:
            progress
        case .finished(let outcome):
            GenerateRowsResultView(outcome: outcome, tableName: session.tableName, seed: session.lastRunSeed)
        }
    }

    private var progress: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Inserted \(session.writtenRows) of ^[\(session.targetRows) row](inflect: true)…")
                .monospacedDigit()
            ProgressView(value: session.progressFraction)
                .progressViewStyle(.linear)
                .accessibilityIdentifier("generate-rows-progress")
            Text(String(localized: "The rows go in as one transaction. Stop rolls it back."))
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // The secondary command leads the footer, apart from Cancel and Generate (DialogFooter's leading slot).
    @ViewBuilder
    private var leadingFooter: some View {
        if session.phase == .configuring {
            Button(String(localized: "Open in Query Editor")) {
                commitEditing()
                openScript()
            }
            .secondaryActionStyle()
            .disabled(!session.canOpenScript)
            .accessibilityIdentifier("generate-rows-open-script")
            if let issue = session.issues.first {
                Label(issue.message, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .accessibilityIdentifier("generate-rows-issue")
            } else if !session.canOpenScript, session.canGenerate {
                Text(String(
                    format: String(localized: "Open in Query Editor takes up to %@ rows."),
                    RowGenerationSession.scriptRowLimit.formatted(.number.grouping(.automatic))
                ))
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(2)
            }
        }
    }

    @ViewBuilder
    private var actionButtons: some View {
        switch session.phase {
        case .loading, .loadFailed:
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
        case .configuring:
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Generate")) {
                commitEditing()
                session.start()
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(!session.canGenerate)
            .accessibilityIdentifier("generate-rows-start")
        case .running:
            Button(String(localized: "Stop")) { session.cancel() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
                .accessibilityIdentifier("generate-rows-cancel")
        case .finished:
            Button(String(localized: "Edit Settings")) { session.editSettings() }
                .secondaryActionStyle()
                .accessibilityIdentifier("generate-rows-edit")
            Button(String(localized: "Done")) { dismiss() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .accessibilityIdentifier("generate-rows-done")
        }
    }

    // A number field writes its value when editing ends, and clicking a button does not end it.
    private func commitEditing() {
        NSApp.keyWindow?.makeFirstResponder(nil)
    }

    private func openScript() {
        do {
            try session.openScript()
        } catch {
            scriptError = ErrorPresentation(
                title: String(localized: "Couldn't Write the Statements"),
                message: error.localizedDescription
            )
        }
    }
}

internal struct GenerateRowsResultView: View {
    internal let outcome: RowGenerationOutcome
    internal let tableName: String
    internal let seed: UInt64?

    internal var body: some View {
        VStack(spacing: 10) {
            Image(systemName: symbol)
                .font(.largeTitle)
                .foregroundStyle(.secondary)
            title
                .font(.headline)
                .multilineTextAlignment(.center)
                .accessibilityIdentifier("generate-rows-result")
            switch outcome {
            case .inserted:
                if let seed {
                    Text("Seed \(String(seed)) made these rows. The next run starts from a new seed.")
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .textSelection(.enabled)
                }
            case .cancelled(let kept):
                keptText(kept)
                    .foregroundStyle(.secondary)
            case .failed(let message, let kept):
                Text(message)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .textSelection(.enabled)
                keptText(kept)
                    .foregroundStyle(.secondary)
            case .unconfirmed(let message, _):
                Text(message)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .textSelection(.enabled)
            }
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var symbol: String {
        switch outcome {
        case .inserted: "checkmark.circle"
        case .cancelled: "stop.circle"
        case .failed, .unconfirmed: "exclamationmark.triangle"
        }
    }

    private var title: Text {
        switch outcome {
        case .inserted(let count):
            Text("Inserted ^[\(count) row](inflect: true) into \(tableName).")
        case .cancelled:
            Text("Stopped.")
        case .failed:
            Text("The rows could not be inserted.")
        case .unconfirmed:
            Text("TablePro cannot tell whether the rows were inserted.")
        }
    }

    private func keptText(_ kept: Int) -> Text {
        guard kept > 0 else { return Text("The transaction was rolled back, so no rows were added.") }
        return Text("It stopped after adding ^[\(kept) row](inflect: true).")
    }
}
