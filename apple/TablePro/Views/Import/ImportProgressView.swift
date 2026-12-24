//
//  ImportProgressView.swift
//  TablePro
//

import SwiftUI

struct ImportProgressView: View {
    @ObservedObject var service: ImportService

    var body: some View {
        TransferProgressSheet(progress: service.state.transferProgress) {
            ImportStopButton(service: service)
        }
    }
}

// An import pauses before it asks, since whether it can still commit depends on where the pause landed.
struct ImportStopButton: View {
    @ObservedObject var service: ImportService

    var body: some View {
        Button(buttonTitle) { service.requestStop() }
            .disabled(service.stopPhase != .running)
            .keyboardShortcut(.cancelAction)
            .secondaryActionStyle()
            .messageAlert(Binding(get: { service.stopQuestion }, set: { _ in })) { question in
                Self.request(
                    for: question,
                    answer: { service.answerStop($0, generation: question.generation) },
                    abandon: { service.stopUnansweredQuestion() }
                )
            }
            .onDisappear { service.stopUnansweredQuestion() }
    }

    // Each pause asks anew, even in the same words, so the generation names the request. An alert that goes away with
    // its sheet reads as Cancel, and Cancel resumes the import nobody watches any more, so that one stops it instead.
    static func request(
        for question: ImportStopQuestion,
        answer: @escaping @MainActor (ImportStopChoice?) -> Void,
        abandon: @escaping @MainActor () -> Void
    ) -> MessageAlertRequest {
        let choices: [ImportStopChoice] = question.ledger.canChooseCommit ? [.commit, .rollBack] : [.rollBack]
        let content = AlertContent(
            title: String(localized: "Stop Import?"),
            message: question.ledger.question,
            kind: kind(offersCommit: question.ledger.canChooseCommit)
        )
        return .answered(content, id: "stop-import-\(question.generation)") { result in
            guard !result.withdrawn else {
                abandon()
                return
            }
            answer(result.answer.map { choices[$0] })
        }
    }

    // Commit keeps part of a file and Roll Back loses what was imported, so neither is offered on Return.
    private static func kind(offersCommit: Bool) -> AlertKind {
        guard offersCommit else { return .command(String(localized: "Stop Import")) }
        return .choice([
            AlertChoice(String(localized: "Stop and Commit")),
            AlertChoice(String(localized: "Stop and Roll Back"), isDestructive: true)
        ])
    }

    private var buttonTitle: String {
        switch service.stopPhase {
        case .running: return String(localized: "Stop")
        case .pausing, .paused: return String(localized: "Pausing…")
        case .stopping, .finished: return String(localized: "Stopping…")
        }
    }
}

extension ImportState {
    var transferProgress: TransferProgress {
        TransferProgress(
            job: .dataImport,
            item: fileName,
            step: TransferProgress.Step(index: fileIndex + 1, count: fileCount),
            completed: Int64(processedStatements),
            total: Int64(estimatedTotalStatements),
            unit: countsRows ? .rows : .statements,
            isEstimate: totalIsEstimate,
            note: statusMessage,
            fileFraction: !countsRows && fileBytes > 0 ? Double(fileBytesRead) / Double(fileBytes) : nil
        )
    }
}
