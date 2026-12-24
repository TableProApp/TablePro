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
                message: message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "generate-rows-load-retry") {
                    Task { await session.loadIfNeeded() }
                }
            )))
        case .configuring:
            GenerateRowsConfigureView(session: session)
        case .running:
            progress
        case .finished(let outcome):
            GenerateRowsResultView(
                outcome: outcome,
                tableName: session.tableName,
                seed: session.lastRunSeed,
                tryAgain: session.canRunAgain ? { @MainActor in session.runAgain() } : nil
            )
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
            if session.canRunAgain {
                // Try Again in the pane is the main action here.
                Button(String(localized: "Done")) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .secondaryActionStyle()
                    .accessibilityIdentifier("generate-rows-done")
            } else {
                Button(String(localized: "Done")) { dismiss() }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionStyle()
                    .accessibilityIdentifier("generate-rows-done")
            }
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
    // Nil when running the same rows again could add them twice.
    internal let tryAgain: (@MainActor () -> Void)?

    internal var body: some View {
        StatePane(Self.state(for: outcome, tableName: tableName, seed: seed, tryAgain: tryAgain))
    }

    internal static func state(
        for outcome: RowGenerationOutcome,
        tableName: String,
        seed: UInt64?,
        tryAgain: (@MainActor () -> Void)?
    ) -> PaneState {
        switch outcome {
        case .inserted(let count):
            let seedNote = seed.map {
                String(format: String(localized: "Seed %@ made these rows. The next run starts from a new seed."), String($0))
            }
            return .empty(PaneState.Empty(
                title: String(localized: "Rows Inserted"),
                message: joined([insertedText(count, tableName: tableName), seedNote]),
                systemImage: "checkmark.circle",
                messageIdentifier: resultIdentifier
            ))
        case .cancelled(let kept):
            return .empty(PaneState.Empty(
                title: String(localized: "Insert Stopped"),
                message: keptText(kept),
                systemImage: "stop.circle",
                messageIdentifier: resultIdentifier
            ))
        case .failed(let message, let kept):
            return .failed(PaneState.Failure(
                title: String(localized: "Couldn't Insert the Rows"),
                message: joined([message, keptText(kept)]),
                primary: tryAgain.map {
                    PaneAction(String(localized: "Try Again"), identifier: "generate-rows-retry", perform: $0)
                },
                messageIdentifier: resultIdentifier
            ))
        case .unconfirmed(let message, _):
            return .failed(PaneState.Failure(
                title: String(localized: "Couldn't Confirm the Insert"),
                message: joined([String(localized: "TablePro cannot tell whether the rows were inserted."), message]),
                messageIdentifier: resultIdentifier
            ))
        }
    }

    private static let resultIdentifier = "generate-rows-result"

    private static func joined(_ lines: [String?]) -> String {
        lines.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: "\n")
    }

    private static func insertedText(_ count: Int, tableName: String) -> String {
        count == 1
            ? String(format: String(localized: "Inserted 1 row into “%@”."), tableName)
            : String(format: String(localized: "Inserted %1$@ rows into “%2$@”."), count.formatted(), tableName)
    }

    private static func keptText(_ kept: Int) -> String {
        switch kept {
        case ...0: String(localized: "The transaction was rolled back, so no rows were added.")
        case 1: String(localized: "It stopped after adding 1 row.")
        default: String(format: String(localized: "It stopped after adding %@ rows."), kept.formatted())
        }
    }
}
