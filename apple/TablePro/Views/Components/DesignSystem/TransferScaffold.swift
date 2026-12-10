//
//  TransferScaffold.swift
//  TablePro
//

import SwiftUI

internal enum TransferStage: Equatable {
    case form
    case running
    case finished
}

// Export, the imports, backup, restore, Copy To and Duplicate Database: the form's steps on the dialog scaffold, then
// the shared progress, then the shared result, each in place of the last inside one sheet.
// A ZStack, not a Group, whose modifiers reach each stage: a stage switch must not run onDisappear.
// No presentation sizing: a fitted sheet kept its opening width when Export's columns widened, and on macOS 27 it took a
// minimum height of about 930 pt from the row import form, past the bottom of a 768 pt screen.
internal struct TransferScaffold<Form: View, Status: View, Actions: View, Running: View, Finished: View>: View {
    private let title: String
    private let lead: String?
    private let stage: TransferStage
    private let form: Form
    private let status: Status
    private let actions: Actions
    private let running: Running
    private let finished: Finished

    internal init(
        _ title: String,
        lead: String? = nil,
        stage: TransferStage,
        @ViewBuilder form: () -> Form,
        @ViewBuilder status: () -> Status,
        @ViewBuilder actions: () -> Actions,
        @ViewBuilder running: () -> Running,
        @ViewBuilder finished: () -> Finished
    ) {
        self.title = title
        self.lead = lead
        self.stage = stage
        self.form = form()
        self.status = status()
        self.actions = actions()
        self.running = running()
        self.finished = finished()
    }

    internal var body: some View {
        ZStack {
            switch stage {
            case .form:
                DialogScaffold(title, lead: lead) {
                    form
                } auxiliary: {
                    status
                } actions: {
                    actions
                }
            case .running:
                running
            case .finished:
                finished
            }
        }
    }
}

internal extension TransferScaffold where Status == EmptyView {
    init(
        _ title: String,
        lead: String? = nil,
        stage: TransferStage,
        @ViewBuilder form: () -> Form,
        @ViewBuilder actions: () -> Actions,
        @ViewBuilder running: () -> Running,
        @ViewBuilder finished: () -> Finished
    ) {
        self.init(
            title,
            lead: lead,
            stage: stage,
            form: form,
            status: { EmptyView() },
            actions: actions,
            running: running,
            finished: finished
        )
    }
}

// A sheet's status line beside its buttons: what is missing before the primary can run, or what is still loading.
internal struct TransferStatusText: View {
    private let text: String
    private let severity: NoticeSeverity?

    internal init(_ text: String, severity: NoticeSeverity? = nil) {
        self.text = text
        self.severity = severity
    }

    internal var body: some View {
        Group {
            if let severity {
                NoticeLabel(text, severity: severity)
            } else {
                Text(text)
                    .foregroundStyle(.secondary)
            }
        }
        .font(.callout)
        .lineLimit(2)
        .help(text)
    }
}
