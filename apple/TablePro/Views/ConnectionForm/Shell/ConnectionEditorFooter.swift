//
//  ConnectionEditorFooter.swift
//  TablePro
//

import AppKit
import SwiftUI

// What the footer's buttons ask the editor for: each ends editing first, so a half-typed value counts.
struct ConnectionEditorActions {
    var test: () -> Void
    var save: () -> Void
    var commit: () -> Void
    var cancel: () -> Void
    // Only a new connection goes back to the engine step.
    var back: (() -> Void)?
    var copyURL: () -> Void
    var duplicate: () -> Void
    var export: () -> Void
    var delete: () -> Void
}

// Test and its result lead; More, Cancel and the one primary trail: Connect for a new connection, Save for one that
// exists. A new connection's Back sits beside Connect, as a step back sits beside the step forward. The rest of the
// commands sit in More.
struct ConnectionEditorFooter: View {
    @ObservedObject var store: ConnectionEditorStore
    let actions: ConnectionEditorActions

    // One stable container carries the presentations, so a sheet stays up if the record goes missing under it.
    var body: some View {
        VStack(spacing: 0) {
            if store.isRecordMissing {
                Color.clear.frame(height: 0)
            } else {
                DialogFooter {
                    testButton
                    ConnectionEditorCommitStatus(store: store)
                        .layoutPriority(-1)
                } actions: {
                    moreMenu
                    Button(String(localized: "Cancel"), action: actions.cancel)
                        .keyboardShortcut(.cancelAction)
                        .secondaryActionStyle()
                        .fixedSize()
                        .accessibilityIdentifier("connection-form-cancel")
                    if let back = actions.back {
                        Button(String(localized: "Back"), action: back)
                            .secondaryActionStyle()
                            .fixedSize()
                            .help(String(localized: "Choose another kind of database"))
                            .accessibilityIdentifier("connection-form-back")
                    }
                    Button(store.isNew ? String(localized: "Connect") : String(localized: "Save"), action: actions.commit)
                        .keyboardShortcut(.defaultAction)
                        .primaryActionStyle()
                        .disabled(!store.canCommit)
                        .fixedSize()
                        .help(primaryHelp)
                        .accessibilityIdentifier(store.isNew ? "connection-form-save-connect" : "connection-form-save")
                }
                .padding()
            }
        }
        .modifier(ConnectionEditorPresentations(store: store))
    }

    private var primaryHelp: String {
        if let issue = store.firstBlockingIssue {
            return issue.message
        }
        return store.isNew ? String(localized: "Save the connection and connect") : String(localized: "Save the connection")
    }

    private var testButton: some View {
        Button(store.isTesting ? String(localized: "Cancel Test") : String(localized: "Test Connection"), action: actions.test)
            .secondaryActionStyle()
            .disabled(!store.isTesting && !store.canTest)
            .fixedSize()
            .accessibilityIdentifier("connection-form-test")
    }

    private var moreMenu: some View {
        Menu {
            if store.isNew {
                Button(action: actions.save) {
                    Label(String(localized: "Save Without Connecting"), systemImage: "square.and.arrow.down")
                }
                .disabled(!store.canCommit)
                .accessibilityIdentifier("connection-form-save")
                Divider()
            } else if store.canActOnSavedRecord {
                Button(action: actions.duplicate) {
                    Label(String(localized: "Duplicate"), systemImage: "plus.square.on.square")
                }
                .accessibilityIdentifier("connection-form-duplicate")
            }
            if store.canCopyURL {
                Button(action: actions.copyURL) {
                    Label(String(localized: "Copy URL"), systemImage: "link")
                }
                .accessibilityIdentifier("connection-form-copy-url")
            }
            if store.canActOnSavedRecord {
                Button(action: actions.export) {
                    Label(String(localized: "Export…"), systemImage: "square.and.arrow.up")
                }
                .accessibilityIdentifier("connection-form-export")
            }
            if store.canDelete {
                Divider()
                Button(role: .destructive, action: actions.delete) {
                    Label {
                        Text(String(localized: "Delete…"))
                    } icon: {
                        Image(nsImage: Self.destructiveSymbol)
                    }
                }
                .accessibilityIdentifier("connection-form-delete")
            }
        } label: {
            // The circle is the symbol's own, so the button needs no bezel sized to a text line.
            Label(String(localized: "More"), systemImage: "ellipsis.circle")
                .labelStyle(.iconOnly)
                .imageScale(.large)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(String(localized: "More"))
        .accessibilityIdentifier("connection-form-more")
        .menuAccessibilityLabel(String(localized: "More"))
    }

    // A menu item draws a template image in its own text colour, so the red is baked into a non-template copy.
    private static var destructiveSymbol: NSImage {
        let image = NSImage(systemSymbolName: "trash", accessibilityDescription: nil)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(paletteColors: [.systemRed])) ?? NSImage()
        image.isTemplate = false
        return image
    }
}

// Beside Test, wrapping to a second line rather than cutting a result short; the whole text is in the tooltip.
struct ConnectionEditorCommitStatus: View {
    @ObservedObject var store: ConnectionEditorStore
    @ObservedObject private var activity: ConnectionPaneActivity

    init(store: ConnectionEditorStore) {
        _store = ObservedObject(wrappedValue: store)
        _activity = ObservedObject(wrappedValue: store.recoveryActivity)
    }

    var body: some View {
        if store.isLibraryUnreadable {
            let message = ConnectionEditorSaveError.libraryUnreadable.errorDescription ?? ""
            NoticeLabel(message, severity: .error)
                .lineLimit(2)
                .help(message)
        } else if activity.work != nil {
            ConnectionTestRecoveryStatus(activity: activity)
        } else if store.testState != .idle {
            // A test result outranks a blocking issue: Test needs no name, and its result would never show otherwise.
            testStatus
        } else if let issue = store.firstBlockingIssue {
            // Save goes to the issue either way, so the footer says why; it turns red only once the issue is revealed.
            Button {
                store.reveal(issue)
            } label: {
                if store.isRevealed(issue) {
                    NoticeLabel(issue.message, severity: .error)
                        .lineLimit(2)
                } else {
                    Text(verbatim: issue.message)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            }
            .buttonStyle(.plain)
            .help(issue.message)
            .accessibilityHint(String(localized: "Shows the setting to fix"))
            .accessibilityIdentifier("connection-form-validation")
        }
    }

    @ViewBuilder
    private var testStatus: some View {
        switch store.testState {
        case .idle:
            EmptyView()
        case .running:
            HStack(spacing: 6) {
                ProgressView()
                    .controlSize(.small)
                Text(String(localized: "Testing…"))
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("connection-form-test-status")
        case .succeeded(let success):
            HStack(spacing: 6) {
                NoticeLabel(success.summary, severity: success.warning == nil ? .success : .warning)
                    .lineLimit(2)
                    .help([success.summary, success.warning].compactMap { $0 }.joined(separator: "\n"))
                    .accessibilityIdentifier("connection-form-test-status")
                if let warning = success.warning {
                    ConnectionTestDetailsButton {
                        ConnectionTestDetails(title: success.summary, message: warning)
                    }
                    .accessibilityIdentifier("connection-form-test-warning")
                }
            }
        case .failed(let failure):
            HStack(spacing: 6) {
                NoticeLabel(failure.summary, severity: failure.asksFirst ? .info : .error)
                    .lineLimit(2)
                    .help([failure.summary, failure.message].joined(separator: "\n"))
                    .accessibilityIdentifier("connection-form-test-status")
                if failure.asksFirst, let action = failure.recoveryAction {
                    Button(action.title) { store.performTestRecovery() }
                        .controlSize(.small)
                        .accessibilityIdentifier("connection-form-test-recovery")
                }
                ConnectionTestDetailsButton {
                    ConnectionTestDetails(
                        title: failure.summary,
                        message: failure.message,
                        recoverySuggestion: failure.suggestion,
                        recoveryTitle: failure.recoveryAction?.title,
                        recover: { store.performTestRecovery() }
                    )
                }
            }
        }
    }
}

private struct ConnectionTestDetailsButton<Details: View>: View {
    @ViewBuilder let details: () -> Details
    @State private var isShowingDetails = false

    var body: some View {
        Button(String(localized: "Details")) {
            isShowingDetails = true
        }
        .buttonStyle(.link)
        .fixedSize()
        .help(String(localized: "Show what the server said"))
        .popover(isPresented: $isShowingDetails, arrowEdge: .top) {
            details()
        }
    }
}

// Read only: what failed and what to check in plain words, then the server's own words, and the one fix TablePro can
// start. Opaque, so the form under the popover never shows through the server's text.
private struct ConnectionTestDetails: View {
    let title: String
    let message: String
    var recoverySuggestion: String?
    var recoveryTitle: String?
    var recover: () -> Void = {}

    @Environment(\.dismiss) private var dismiss

    private var plainSummary: String? {
        guard let recoverySuggestion, !recoverySuggestion.isEmpty else { return nil }
        return recoverySuggestion
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.headline)
                .fixedSize(horizontal: false, vertical: true)
            if let plainSummary {
                Text(verbatim: plainSummary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if isLong {
                ScrollView {
                    messageText
                }
                .frame(height: 160)
            } else {
                messageText
            }
            if let recoveryTitle {
                Button(recoveryTitle) {
                    dismiss()
                    recover()
                }
                .padding(.top, 2)
            }
        }
        .padding(16)
        .frame(width: 360, alignment: .leading)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    // A popover sizes to its content, so text past about eight lines scrolls inside a fixed height instead.
    private var isLong: Bool {
        message.count > 480 || message.split(separator: "\n", omittingEmptySubsequences: false).count > 8
    }

    // The server's words are the detail under a plain summary, and the whole story without one.
    private var messageText: some View {
        Text(verbatim: message)
            .foregroundStyle(plainSummary == nil ? HierarchicalShapeStyle.primary : HierarchicalShapeStyle.secondary)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("connection-form-test-message")
    }
}

// An install or a sign-in a failed Test offered, in the status's place until it ends.
private struct ConnectionTestRecoveryStatus: View {
    @ObservedObject var activity: ConnectionPaneActivity

    var body: some View {
        HStack(spacing: 6) {
            switch activity.work {
            case .installingDriver(let driverName, let display):
                if let fraction = display.fraction {
                    ProgressView(value: fraction)
                        .frame(width: 80)
                } else {
                    ProgressView()
                        .controlSize(.small)
                }
                Text(ConnectionPaneActivity.progressText(
                    driverName: driverName,
                    display: display,
                    downloadSize: activity.downloadSize
                ))
                .foregroundStyle(.secondary)
                .lineLimit(2)
            case .signingIn:
                ProgressView()
                    .controlSize(.small)
                Text(String(localized: "Waiting for you to sign in with your browser…"))
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            case nil:
                EmptyView()
            }
            Button(String(localized: "Cancel")) { activity.cancel() }
                .controlSize(.small)
                .disabled(!activity.canCancel)
                .accessibilityIdentifier("connection-form-test-recovery-cancel")
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connection-form-test-status")
    }
}
