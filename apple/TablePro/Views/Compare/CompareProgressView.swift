//
//  CompareProgressView.swift
//  TablePro
//
//  What the comparison is doing right now, how to stop it, and what it said.
//
//  Cancel updates the button synchronously and never waits on the driver:
//  `Task.cancel()` is cooperative, so a driver already blocked in a C call
//  cannot be interrupted and may complete long after the user gave up.
//
//  The root carries no padding of its own, so a host that already draws a strip
//  around it does not end up padding it twice.
//

import SwiftUI

internal struct CompareProgressView: View {
    @ObservedObject internal var session: CompareSyncSession

    internal var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if session.isBusy {
                activityRow
            }
        }
    }

    private var activityRow: some View {
        HStack(spacing: 8) {
            progressBar
                .frame(maxWidth: 200)
            Button("Cancel") {
                session.stopRunningWork()
            }
            .controlSize(.small)
            .accessibilityIdentifier("compare.progress.cancel")
        }
    }

    /// `session.progress` exists only for a run whose total is known. Everything else reports no
    /// countable unit of work, so it stays indeterminate rather than inventing one.
    @ViewBuilder
    private var progressBar: some View {
        if let progress = session.progress {
            ProgressView(progress)
                .progressViewStyle(.linear)
        } else {
            ProgressView()
                .progressViewStyle(.linear)
        }
    }
}

// Inline rather than an alert: a message is set when work stops, and a restored window can raise several at once.
internal struct CompareMessageBanner: View {
    private static let detailLineLimit = 8

    @ObservedObject internal var session: CompareSyncSession
    internal let actions: CompareResultsActions

    internal var body: some View {
        VStack(spacing: 0) {
            // A setup problem outlives the reset a setup change performs, so it is dismissed on its own.
            if let message = session.setupErrorMessage {
                row(
                    CompareNotice(severity: .error, title: String(localized: "Connection Not Found"), detail: message),
                    action: chooseEndpointAction
                ) {
                    session.setupErrorMessage = nil
                }
            }
            if let message = session.errorMessage {
                row(
                    CompareNotice(severity: .error, title: session.failedWork.title, detail: message),
                    action: nextStepAction
                ) {
                    session.errorMessage = nil
                }
            }
            if let notice = session.notice {
                row(notice, action: nil) {
                    session.notice = nil
                }
            }
        }
    }

    @ViewBuilder
    private func row(_ notice: CompareNotice, action: PaneAction?, onDismiss: @escaping () -> Void) -> some View {
        NoticeBar(
            severity: notice.severity,
            message: notice.title,
            detail: notice.detail.map { RevealedText($0).plainText },
            actions: [action].compactMap { $0 },
            detailLineLimit: Self.detailLineLimit,
            onDismiss: onDismiss
        )
        Divider()
    }

    private var chooseEndpointAction: PaneAction? {
        guard session.canChangeSetup, let side = session.missingEndpointSide else { return nil }
        return PaneAction(side.placeholderTitle, identifier: "compare.message.chooseEndpoint") {
            actions.chooseEndpoint(side)
        }
    }

    private var nextStepAction: PaneAction? {
        let work = session.failedWork
        guard work == .script ? session.canBuildScript : session.canCompare else { return nil }
        return PaneAction(work.nextStepTitle, identifier: "compare.message.nextStep") {
            if work == .script {
                actions.generateScript()
            } else {
                actions.compare()
            }
        }
    }
}
