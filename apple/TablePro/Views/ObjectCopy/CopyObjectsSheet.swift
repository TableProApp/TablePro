//
//  CopyObjectsSheet.swift
//  TablePro
//
//  Copy To, and Duplicate Database, in one sheet. Two steps, not one: the script cannot be built without reaching
//  both databases. Configuring costs nothing, Continue pays for the reads, and Copy writes. Rows only, into existing
//  tables, has no script to review, so its form copies in one step.
//

import SwiftUI

internal struct CopyObjectsSheet: View {
    @Environment(\.dismiss) private var dismiss

    @StateObject private var session: ObjectCopySession
    @StateObject private var transfer: TableTransferSession
    @State private var isChoosingTarget = false
    @State private var hostWindow: NSWindow?
    private let sheetWork: SheetWorkScope?

    internal init(
        launch: ObjectCopyLaunchRequest,
        connection: DatabaseConnection,
        sheetWork: SheetWorkScope? = nil
    ) {
        self.sheetWork = sheetWork
        _transfer = StateObject(wrappedValue: TableTransferSession(source: launch.source, sourceConnection: connection))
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
            Group {
                if session.copiesRowsOnly {
                    TableTransferProgressSheet(service: transfer.service, wrapsEachTable: transfer.wrapsEachTable)
                } else {
                    TransferProgressSheet(progress: session.transferProgress) { session.cancel() }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("copy-objects-progress")
        } finished: {
            if case .finished(let result) = transfer.phase {
                TransferResultView(
                    result,
                    onBack: result.returnsToForm ? { transfer.backToForm() } : nil,
                    onDone: { dismiss() }
                )
            } else if let result = session.result {
                TransferResultView(TransferResults.objectCopy(result), onDone: { dismiss() }) {
                    ObjectCopyResultNotes(result: result)
                } actions: {
                    EmptyView()
                }
            }
        }
        .background {
            WindowAccessor { window in hostWindow = window }
        }
        .onChange(of: session.tableTransfer) { input in
            guard let input else { return }
            Task { await transfer.adopt(input) }
        }
        .task {
            if let input = session.tableTransfer { await transfer.adopt(input) }
            await session.loadObjects()
            await session.loadCreateDatabaseForm()
        }
        // The result step's only button owns Return, so Escape would die there. While copying, Stop owns
        // Escape and asks first.
        .onExitCommand {
            guard stage != .running else { return }
            close()
        }
    }

    private var stage: TransferStage {
        if session.copiesRowsOnly {
            switch transfer.phase {
            case .form: return .form
            case .running: return .running
            case .finished: return .finished
            }
        }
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
            CopyObjectsConfigureView(session: session, transfer: transfer, isChoosingTarget: $isChoosingTarget)
        case .reviewing, .copying, .finished:
            CopyObjectsReviewView(session: session)
        }
    }

    @ViewBuilder
    private var statusText: some View {
        if let message = session.copiesRowsOnly ? transfer.errorMessage : session.errorMessage {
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
        } else if session.copiesRowsOnly {
            if !transfer.isLoadingTables, transfer.tableListError == nil, let reason = transfer.disabledReason {
                TransferStatusText(reason)
            }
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
            if session.copiesRowsOnly {
                Button(String(localized: "Copy")) { Task { await copyRows() } }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionStyle()
                    .disabled(!transfer.canCopy)
            } else {
                Button(String(localized: "Continue")) { session.review() }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionStyle()
                    .disabled(session.reviewDisabledReason != nil)
            }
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

    // Emptying the target's tables cannot be undone, so it is confirmed here in words that say so. Every other
    // confirmation a transfer needs is the execution gate's, from Safe Mode.
    private func copyRows() async {
        if transfer.deletesExistingRows {
            guard await AlertHelper.confirm(
                title: transfer.copyTitle,
                message: String(localized: "Every row in each destination table is deleted first. This cannot be undone."),
                confirmButton: String(localized: "Copy"),
                window: hostWindow
            ) else { return }
        }
        await transfer.run(sheetWork: sheetWork)
    }
}

// The session holds its service, which only a view of its own can observe.
private struct TableTransferProgressSheet: View {
    @ObservedObject var service: TableTransferService
    let wrapsEachTable: Bool

    var body: some View {
        TransferProgressSheet(progress: progress, onStop: { service.cancel() })
    }

    private var progress: TransferProgress {
        TransferProgress(
            job: .tableTransfer(wrapsEachTable: wrapsEachTable, linksTables: service.state.sharesTransaction),
            item: service.state.currentTable,
            step: TransferProgress.Step(index: service.state.currentTableIndex, count: service.state.totalTables),
            completed: Int64(service.state.transferredRows),
            unit: .rows
        )
    }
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
