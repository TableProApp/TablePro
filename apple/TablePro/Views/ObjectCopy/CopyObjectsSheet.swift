//
//  CopyObjectsSheet.swift
//  TablePro
//
//  Copy To, and Duplicate Database, in one sheet. Two steps, not one: the script cannot be built without reaching
//  both databases. Configuring costs nothing, Continue pays for the reads, and Copy writes.
//

import SwiftUI

internal struct CopyObjectsSheet: View {
    @Environment(\.dismiss) private var dismiss

    @StateObject private var session: ObjectCopySession
    @State private var isChoosingTarget = false
    private let onCopyRows: ((TableTransferLaunch) -> Void)?

    internal init(
        launch: ObjectCopyLaunchRequest,
        connection: DatabaseConnection,
        onCopyRows: ((TableTransferLaunch) -> Void)? = nil
    ) {
        self.onCopyRows = onCopyRows
        _session = StateObject(wrappedValue: ObjectCopySession(
            mode: launch.mode,
            source: launch.source,
            sourceConnection: connection,
            preselection: launch.preselection
        ))
    }

    internal var body: some View {
        TransferScaffold(
            session.title,
            lead: session.source.qualifiedDescription,
            stage: stage
        ) {
            content
                .frame(minWidth: 720, idealWidth: 760, minHeight: 420, idealHeight: 480)
        } status: {
            statusText
        } actions: {
            actionButtons
        } running: {
            TransferProgressSheet(progress: session.transferProgress) { session.cancel() }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("copy-objects-progress")
        } finished: {
            if let result = session.result {
                TransferResultView(TransferResults.objectCopy(result), onDone: { dismiss() }) {
                    ObjectCopyResultNotes(result: result)
                } actions: {
                    EmptyView()
                }
            }
        }
        .task {
            await session.loadObjects()
            await session.loadCreateDatabaseForm()
        }
        // The result step's only button owns Return, so Escape would die there. While copying, Stop owns
        // Escape and asks first.
        .onExitCommand {
            guard session.step != .copying else { return }
            close()
        }
    }

    private var stage: TransferStage {
        switch session.step {
        case .configuring, .reviewing: return .form
        case .copying: return .running
        case .finished: return session.result == nil ? .form : .finished
        }
    }

    // Leaving cancels the work the sheet started: `review()` holds a task that reads both databases, and
    // `backToConfiguring()` cancels it too, so the two exits agree.
    private func close() {
        session.cancel()
        dismiss()
    }

    @ViewBuilder
    private var content: some View {
        switch session.step {
        case .configuring:
            CopyObjectsConfigureView(session: session, isChoosingTarget: $isChoosingTarget)
        case .reviewing, .copying, .finished:
            CopyObjectsReviewView(session: session)
        }
    }

    @ViewBuilder
    private var statusText: some View {
        if let message = session.errorMessage {
            // A driver's message often runs past two lines, so it stays selectable and whole in the tooltip.
            Label {
                RevealedTextView(message)
                    .foregroundStyle(.secondary)
            } icon: {
                Image(systemName: NoticeSeverity.error.symbolName)
                    .foregroundStyle(NoticeSeverity.error.tint)
                    .accessibilityHidden(true)
            }
            .font(.callout)
            .lineLimit(2)
            .textSelection(.enabled)
            .help(RevealedText(message).plainText)
        } else if session.step == .configuring, let reason = session.reviewDisabledReason {
            TransferStatusText(reason)
        } else if session.step == .reviewing, session.plan?.isEmpty == true {
            TransferStatusText(String(localized: "Pair a column with Columns… to copy rows."))
        }
    }

    @ViewBuilder
    private var actionButtons: some View {
        switch session.step {
        case .configuring:
            Button(String(localized: "Cancel")) { close() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            if let route = session.rowCopyRoute, let onCopyRows {
                Button(String(localized: "Copy Rows Instead…")) {
                    if case .available(let launch) = route { onCopyRows(launch) }
                }
                .secondaryActionStyle()
                .disabled(route == .spansSchemas)
                .help(route == .spansSchemas
                    ? String(localized: "Copy Rows Instead copies tables from one schema. Tick tables from one schema.")
                    : String(localized: "Copy the rows of the ticked tables into tables that already exist on the target."))
                .accessibilityIdentifier("copy-objects-copy-rows")
            }
            Button(String(localized: "Continue")) { session.review() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(session.reviewDisabledReason != nil)
        case .reviewing, .copying, .finished:
            // Reading the script is where a user decides against the whole copy, so leaving is a button here.
            Button(String(localized: "Cancel")) { close() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Back")) { session.backToConfiguring() }
                .secondaryActionStyle()
            Button(String(localized: "Copy")) { session.start() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(session.plan?.isEmpty ?? true)
        }
    }
}

internal enum ObjectCopyRowRoute: Equatable {
    case available(TableTransferLaunch)
    // The row copy lists one schema, so tables ticked across schemas wait for the user to narrow them, never get dropped.
    case spansSchemas
}

// What the sidebar hands the sheet.
internal struct ObjectCopyLaunchRequest: Hashable, Identifiable, Sendable {
    internal let mode: ObjectCopyMode
    internal let source: DatabaseEndpoint
    internal let preselection: ObjectCopyPreselection

    internal init(mode: ObjectCopyMode, source: DatabaseEndpoint, preselection: ObjectCopyPreselection) {
        self.mode = mode
        self.source = source
        self.preselection = preselection
    }

    internal var id: String {
        "\(mode)|\(source.id)|\(preselectionKey)"
    }

    private var preselectionKey: String {
        switch preselection {
        case .wholeScope:
            return "*"
        case .objects(let objects):
            return objects.map(\.id).sorted().joined(separator: ",")
        }
    }
}

internal extension ObjectCopySession {
    // Several engines answer the row count from statistics, so the total is only ever about.
    var transferProgress: TransferProgress {
        TransferProgress(
            job: .objectCopy,
            item: currentObject,
            completed: Int64(copiedRows),
            total: plan.map { Int64($0.estimatedRowTotal) },
            unit: .rows,
            isEstimate: true
        )
    }
}
